//! Sign-in of organizations (802.1X): PEAP with a user name and password, or EAP-TLS
//! with a certificate. For Wi-Fi, and EAP-TLS also for VPN connections.
//! The XML follows Windows' own schemas (%SystemRoot%\schemas\EAPHost and EAPMethods).
use super::*;

late! {
    "wlanapi.dll";
    fn WlanSetProfileEapXmlUserData(h: HANDLE, g: *const GUID, name: *const u16, flags: u32, xml: *const u16, res: *mut c_void) -> u32 = 127;
}
late! {
    "eappcfg.dll";
    fn EapHostPeerConfigXml2Blob(flags: u32, node: *mut c_void, size: *mut u32, blob: *mut *mut u8, method: *mut [u32; 4], err: *mut *mut u8) -> u32 = 127;
    fn EapHostPeerFreeMemory(p: *mut u8) -> () = ();
    fn EapHostPeerFreeErrorMemory(p: *mut u8) -> () = ();
}
#[repr(C)]
struct CertContext {
    encoding: u32,
    data: *const u8,
    len: u32,
    info: *const u8,
    store: isize,
}
#[link(name = "crypt32", kind = "raw-dylib")]
extern "system" {
    fn CertOpenSystemStoreW(prov: usize, name: *const u16) -> isize;
    fn CertCloseStore(s: isize, flags: u32) -> BOOL;
    fn CertEnumCertificatesInStore(s: isize, prev: *const CertContext) -> *const CertContext;
    fn CertGetNameStringW(c: *const CertContext, kind: u32, flags: u32, para: *const c_void, buf: *mut u16, n: u32) -> u32;
    fn CertGetCertificateContextProperty(c: *const CertContext, prop: u32, data: *mut u8, n: *mut u32) -> BOOL;
}

#[derive(Clone)]
pub struct Cert {
    pub name: String,
    pub thumb: String,
}
/// Valid certificates of one of the user's stores: "MY" (only those with their key) or "ROOT".
pub fn certs(store: &str) -> Vec<Cert> {
    let mut v: Vec<Cert> = vec![];
    unsafe {
        let s = CertOpenSystemStoreW(0, wz(store).as_ptr());
        if s == 0 {
            return v;
        }
        let mut c: *const CertContext = std::ptr::null();
        loop {
            // frees the one before
            c = CertEnumCertificatesInStore(s, c);
            if c.is_null() {
                break;
            }
            let mut n = 0u32;
            if store == "MY" && CertGetCertificateContextProperty(c, 2 /*key provider*/, std::ptr::null_mut(), &mut n) == 0 {
                continue;
            }
            // CERT_INFO: NotBefore at 64, NotAfter at 72
            let i = (*c).info;
            let time = |at: usize| r32(i, at) as u64 | (r32(i, at + 4) as u64) << 32;
            let now = now_filetime();
            if i.is_null() || now < time(64) || now > time(72) {
                continue;
            }
            let mut hash = [0u8; 20];
            let mut n = 20u32;
            if CertGetCertificateContextProperty(c, 3 /*SHA-1*/, hash.as_mut_ptr(), &mut n) == 0 || n != 20 {
                continue;
            }
            let text = |flags: u32| {
                let mut b = [0u16; 256];
                CertGetNameStringW(c, 4 /*simple display*/, flags, std::ptr::null(), b.as_mut_ptr(), 256);
                from_wz(&b)
            };
            let (name, by) = (text(0), text(1 /*issuer*/));
            let name = if store == "MY" && by != name && !by.is_empty() { tf!("{0} (from {1})", name, by) } else { name };
            let thumb: String = hash.iter().map(|b| format!("{b:02x}")).collect();
            if !v.iter().any(|x| x.thumb == thumb) {
                v.push(Cert { name, thumb });
            }
        }
        CertCloseStore(s, 0);
    }
    v.sort_by_key(|c| c.name.to_lowercase());
    // two with the same name: tell them apart
    for i in 0..v.len() {
        if v.iter().filter(|c| c.name == v[i].name).count() > 1 {
            let t = format!("{} [{}]", v[i].name, &v[i].thumb[..8]);
            v[i].name = t;
        }
    }
    v
}

#[derive(Clone, Default, Debug)]
pub struct Eap {
    /// EAP-TLS with a certificate; otherwise PEAP with a password (EAP-MSCHAPv2)
    pub tls: bool,
    pub user: String,
    pub password: String,
    /// What is sent before the server is known, instead of the user name.
    pub outer: String,
    /// Thumbprint of the user's certificate; empty: Windows picks it.
    pub cert: String,
    /// Check the server: names separated by ; and the authority of its certificate.
    pub check: bool,
    pub servers: String,
    pub root: String,
}
const EAP: &str = "http://www.microsoft.com/provisioning";
impl Eap {
    fn method(&self) -> String {
        let c = format!("xmlns=\"{EAP}/EapCommon\"");
        format!("<EapMethod><Type {c}>{}</Type><VendorId {c}>0</VendorId><VendorType {c}>0</VendorType><AuthorId {c}>0</AuthorId></EapMethod>", if self.tls { 13 } else { 25 })
    }
    /// The settings of the connection (EapHostConfig).
    pub fn config(&self) -> String {
        let server = format!("<ServerValidation><DisableUserPromptForServerValidation>true</DisableUserPromptForServerValidation><ServerNames>{}</ServerNames>{}</ServerValidation>", esc(&self.servers), if self.root.is_empty() { String::new() } else { format!("<TrustedRootCA>{}</TrustedRootCA>", self.root) });
        let checks = |ns: &str| format!("<PerformServerValidation xmlns=\"{EAP}/{ns}\">{}</PerformServerValidation><AcceptServerName xmlns=\"{EAP}/{ns}\">{}</AcceptServerName>", self.check, self.check && !self.servers.is_empty());
        let body = if self.tls {
            format!("<Type>13</Type><EapType xmlns=\"{EAP}/EapTlsConnectionPropertiesV1\"><CredentialsSource><CertificateStore><SimpleCertSelection>true</SimpleCertSelection></CertificateStore></CredentialsSource>{server}<DifferentUsername>{}</DifferentUsername>{}</EapType>", !self.user.is_empty(), checks("EapTlsConnectionPropertiesV2"))
        } else {
            let outer = if self.outer.is_empty() {
                String::new()
            } else {
                format!("<IdentityPrivacy xmlns=\"{EAP}/MsPeapConnectionPropertiesV2\"><EnableIdentityPrivacy>true</EnableIdentityPrivacy><AnonymousUserName>{}</AnonymousUserName></IdentityPrivacy>", esc(&self.outer))
            };
            format!("<Type>25</Type><EapType xmlns=\"{EAP}/MsPeapConnectionPropertiesV1\">{server}<FastReconnect>true</FastReconnect><InnerEapOptional>false</InnerEapOptional><Eap xmlns=\"{EAP}/BaseEapConnectionPropertiesV1\"><Type>26</Type><EapType xmlns=\"{EAP}/MsChapV2ConnectionPropertiesV1\"><UseWinLogonCredentials>false</UseWinLogonCredentials></EapType></Eap><EnableQuarantineChecks>false</EnableQuarantineChecks><RequireCryptoBinding>false</RequireCryptoBinding><PeapExtensions>{}{outer}</PeapExtensions></EapType>", checks("MsPeapConnectionPropertiesV2"))
        };
        format!("<EapHostConfig xmlns=\"{EAP}/EapHostConfig\">{}<Config xmlns=\"{EAP}/EapHostConfig\"><Eap xmlns=\"{EAP}/BaseEapConnectionPropertiesV1\">{body}</Eap></Config></EapHostConfig>", self.method())
    }
    /// The sign-in of the user (EapHostUserCredentials). None: Windows picks the certificate.
    pub fn credentials(&self) -> Option<String> {
        let base = format!("xmlns=\"{EAP}/BaseEapUserPropertiesV1\"");
        let body = if self.tls {
            if self.cert.is_empty() {
                return None;
            }
            let user = if self.user.is_empty() { String::new() } else { format!("<Username>{}</Username>", esc(&self.user)) };
            format!("<Eap {base}><Type>13</Type><EapType xmlns=\"{EAP}/EapTlsUserPropertiesV1\">{user}<UserCert>{}</UserCert></EapType></Eap>", self.cert)
        } else {
            let (domain, user) = self.user.split_once('\\').unwrap_or(("", &self.user));
            let domain = if domain.is_empty() { String::new() } else { format!("<LogonDomain>{}</LogonDomain>", esc(domain)) };
            let outer = if self.outer.is_empty() { &self.user } else { &self.outer };
            format!("<Eap {base}><Type>25</Type><EapType xmlns=\"{EAP}/MsPeapUserPropertiesV1\"><RoutingIdentity>{}</RoutingIdentity><Eap {base}><Type>26</Type><EapType xmlns=\"{EAP}/MsChapV2UserPropertiesV1\"><Username>{}</Username><Password>{}</Password>{domain}</EapType></Eap></EapType></Eap>", esc(outer), esc(user), esc(&self.password))
        };
        Some(format!("<?xml version=\"1.0\"?><EapHostUserCredentials xmlns=\"{EAP}/EapHostUserCredentials\">{}<Credentials>{body}</Credentials></EapHostUserCredentials>", self.method()))
    }
}

/// Profile XML of a Wi-Fi network with an organization's sign-in.
pub fn wifi_xml(ssid: &str, auth: u32, cipher: u32, eap: &Eap, auto: bool, hidden: bool) -> Result<String, String> {
    let (a, e) = match auth {
        3 => ("WPA", if cipher == 2 { "TKIP" } else { "AES" }),
        6 => ("WPA2", if cipher == 2 { "TKIP" } else { "AES" }),
        8 => ("WPA3ENT192", "GCMP256"),
        11 => ("WPA3ENT", "AES"),
        _ => return Err(tr!("This network doesn't use an organization's sign-in.").into()),
    };
    // the same as an open network, with another security part
    let x = super::wifi_xml(ssid, 1, 0, "", auto, hidden)?;
    let onex = format!("<authEncryption><authentication>{a}</authentication><encryption>{e}</encryption><useOneX>true</useOneX></authEncryption><OneX xmlns=\"http://www.microsoft.com/networking/OneX/v1\"><cacheUserData>true</cacheUserData><authMode>user</authMode><EAPConfig>{}</EAPConfig></OneX>", eap.config());
    with_tag(&x, "security", &onex).ok_or(tr!("The network can't be saved.").into())
}
pub fn is_enterprise(auth: u32) -> bool {
    matches!(auth, 3 | 6 | 8 | 11)
}
/// Save the user's sign-in of a saved network.
pub fn save_sign_in(c: &Wlan, profile: &str, eap: &Eap) -> Done {
    match eap.credentials() {
        Some(x) => code(unsafe { WlanSetProfileEapXmlUserData(c.0, &c.1, wz(profile).as_ptr(), 0, wz(&x).as_ptr(), std::ptr::null_mut()) }),
        None => Ok(()),
    }
}

const ANY_ROOT: &str = "Any that Windows trusts";
const ANY_CERT: &str = "Let Windows choose";
/// Ask for the method, the sign-in and how to check the server. `tls_only`: WPA3-Enterprise 192-bit.
pub fn ask(hwnd: HWND, title: &str, tls_only: bool) -> Option<Eap> {
    let mut e = Eap { check: true, tls: tls_only, ..Default::default() };
    if !tls_only {
        let how = strs(&[tr!("User name and password (PEAP)"), tr!("Certificate (EAP-TLS)")]);
        let r = dialogs::form(hwnd, title, tr!("This network uses the sign-in of an organization, such as a company or school (802.1X)."), vec![Field::choice(tr!("Sign in with"), how, 0)], tr!("Next"))?;
        e.tls = r[0].index() == 1;
    }
    let roots = certs("ROOT");
    let mine = if e.tls { certs("MY") } else { vec![] };
    if e.tls && mine.is_empty() {
        dialogs::error(hwnd, tr!("You have no certificate with its key. Install the one your organization gave you (a .pfx or .p12 file) and try again."));
        return None;
    }
    let names = |first: &str, v: &[Cert]| std::iter::once(first.to_string()).chain(v.iter().map(|c| c.name.clone())).collect::<Vec<_>>();
    let at = |v: &[Cert], t: &str| v.iter().position(|c| c.thumb == t).map_or(0, |i| i + 1);
    let pick = |v: &[Cert], i: usize| i.checked_sub(1).and_then(|i| v.get(i)).map(|c| c.thumb.clone()).unwrap_or_default();
    loop {
        let mut f = if e.tls {
            vec![Field::choice(tr!("Certificate"), names(ANY_CERT, &mine), at(&mine, &e.cert)), Field::text(tr!("User name (only if it isn't the one in the certificate)"), &e.user)]
        } else {
            vec![Field::text(tr!("User name (or domain\\user name)"), &e.user), Field::password(tr!("Password"), &e.password), Field::text(tr!("Name sent unencrypted, for example anonymous (optional)"), &e.outer)]
        };
        let n = f.len();
        f.push(Field::check(tr!("Check that the server is the right one (recommended)"), e.check));
        f.push(Field::text(tr!("Names of the server (separate them with ;)"), &e.servers));
        f.push(Field::choice(tr!("Authority that issued the server's certificate"), names(ANY_ROOT, &roots), at(&roots, &e.root)));
        let r = dialogs::form(hwnd, title, tr!("Your organization knows the name of the server and its authority. Without one of them, Windows can't tell the network from a copy of it."), f, "OK")?;
        if e.tls {
            (e.cert, e.user) = (pick(&mine, r[0].index()), r[1].text().trim().to_string());
        } else {
            (e.user, e.password, e.outer) = (r[0].text().trim().to_string(), r[1].text(), r[2].text().trim().to_string());
        }
        (e.check, e.servers, e.root) = (r[n].bool(), r[n + 1].text().trim().to_string(), pick(&roots, r[n + 2].index()));
        if !e.tls && (e.user.is_empty() || e.password.is_empty()) {
            dialogs::error(hwnd, tr!("Enter your user name and password."));
        } else if e.check && e.servers.is_empty() && e.root.is_empty() {
            dialogs::error(hwnd, tr!("Enter the name of the server, or choose the authority of its certificate."));
        } else if e.check || dialogs::confirm(hwnd, tr!("The server won't be checked"), tr!("Anyone can set up a network with the same name and get your sign-in info. Do you want to continue?")) {
            return Some(e);
        }
    }
}
/// Ask for another sign-in of a saved network, which keeps its other settings.
pub fn ask_sign_in(hwnd: HWND, title: &str, tls: bool) -> Option<Eap> {
    let mut e = Eap { tls, ..Default::default() };
    if tls {
        let mine = certs("MY");
        if mine.is_empty() {
            dialogs::error(hwnd, tr!("You have no certificate with its key."));
            return None;
        }
        let r = dialogs::form(hwnd, title, "", vec![Field::choice(tr!("Certificate"), mine.iter().map(|c| c.name.clone()).collect(), 0)], tr!("Save"))?;
        e.cert = mine.get(r[0].index())?.thumb.clone();
        return Some(e);
    }
    loop {
        let r = dialogs::form(hwnd, title, "", vec![Field::text(tr!("User name (or domain\\user name)"), &e.user), Field::password(tr!("Password"), "")], tr!("Save"))?;
        (e.user, e.password) = (r[0].text().trim().to_string(), r[1].text());
        if !e.user.is_empty() && !e.password.is_empty() {
            return Some(e);
        }
        dialogs::error(hwnd, tr!("Enter your user name and password."));
    }
}

/// Ask how a VPN with a certificate checks its server. Nothing is required: the tunnel
/// already checks the certificate of the address it connects to.
pub fn ask_server(hwnd: HWND, title: &str) -> Option<Eap> {
    let roots = certs("ROOT");
    let names: Vec<String> = std::iter::once(ANY_ROOT.to_string()).chain(roots.iter().map(|c| c.name.clone())).collect();
    let f = vec![Field::check(tr!("Check the server that receives the sign-in (recommended)"), true), Field::text(tr!("Names of the server (optional, separate them with ;)"), ""), Field::choice(tr!("Authority that issued the server's certificate"), names, 0)];
    let r = dialogs::form(hwnd, title, tr!("The certificate comes from the ones you have in Windows. It is chosen when you connect."), f, tr!("Save"))?;
    let e = Eap { tls: true, check: r[0].bool(), servers: r[1].text().trim().to_string(), root: r[2].index().checked_sub(1).and_then(|i| roots.get(i)).map(|c| c.thumb.clone()).unwrap_or_default(), ..Default::default() };
    (e.check || dialogs::confirm(hwnd, tr!("The server won't be checked"), tr!("Another server could pass for the VPN. Do you want to continue?"))).then_some(e)
}

/// The settings as the bytes the method keeps, for the VPN phonebook. Needs COM.
pub fn config_blob(eap: &Eap) -> Result<Vec<u8>, String> {
    const DOM: GUID = iid("88d96a05-f192-11d4-a65f-0040963251e5");
    const IID_DOM: GUID = iid("2933bf95-7b36-11d2-b20e-00c04f983e60");
    type LoadXml = unsafe extern "system" fn(*mut c_void, *mut u16, *mut i16) -> HRESULT;
    type GetObj = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
    unsafe {
        let mut p: *mut c_void = std::ptr::null_mut();
        let hr = CoCreateInstance(&DOM, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_DOM, &mut p);
        if hr != 0 || p.is_null() {
            return Err(error_text(hr as u32));
        }
        let doc = Com(p);
        let s = SysAllocString(wz(&eap.config()).as_ptr());
        let mut ok = 0i16;
        let hr = doc.f::<LoadXml>(65)(doc.0, s, &mut ok);
        SysFreeString(s);
        let mut e: *mut c_void = std::ptr::null_mut();
        if hr != 0 || ok == 0 || doc.f::<GetObj>(45)(doc.0, &mut e) != 0 || e.is_null() {
            return Err(tr!("The settings of the certificate can't be written.").into());
        }
        let root = Com(e);
        let (mut n, mut b, mut method, mut err) = (0u32, std::ptr::null_mut::<u8>(), [0u32; 4], std::ptr::null_mut::<u8>());
        let r = EapHostPeerConfigXml2Blob(0, root.0, &mut n, &mut b, &mut method, &mut err);
        if !err.is_null() {
            EapHostPeerFreeErrorMemory(err);
        }
        if r != 0 || b.is_null() || n == 0 {
            return Err(error_text(r.max(1)));
        }
        let v = std::slice::from_raw_parts(b, n as usize).to_vec();
        EapHostPeerFreeMemory(b);
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every element is closed in order.
    fn balanced(x: &str) -> bool {
        let mut open: Vec<&str> = vec![];
        for t in x.split('<').skip(1) {
            let t = t.split('>').next().unwrap_or("");
            match t.strip_prefix('/') {
                Some(n) if open.pop() != Some(n) => return false,
                None if !t.starts_with('?') => open.push(t.split(' ').next().unwrap_or("")),
                _ => {}
            }
        }
        open.is_empty()
    }
    fn samples() -> [Eap; 3] {
        let root = "a8985d3a65e5e5c4b2d7d66d40c6dd2fb19c5436".to_string();
        [
            Eap { user: "CORP\\ann & bob".into(), password: "a<b>\"c'".into(), outer: "anonymous".into(), check: true, servers: "radius.example.com".into(), root: root.clone(), ..Default::default() },
            Eap { tls: true, cert: root.clone(), user: "ann@example.com".into(), check: true, root, ..Default::default() },
            Eap { user: "ann@example.com".into(), password: "x".into(), ..Default::default() },
        ]
    }
    #[test]
    fn eap_xml() {
        let [peap, tls, open] = samples();
        for e in [&peap, &tls, &open] {
            let x = wifi_xml("Corp & co", 6, 4, e, true, false).unwrap();
            assert!(balanced(&x) && balanced(&e.credentials().unwrap()));
            assert_eq!((tag(&x, "authentication"), tag(&x, "useOneX")), (Some("WPA2"), Some("true")));
            assert_eq!(tag(&x, "Type"), Some(if e.tls { "13" } else { "25" }));
        }
        assert!(peap.config().contains("V2\">true</PerformServerValidation>") && open.config().contains("V2\">false</PerformServerValidation>"));
        let c = peap.credentials().unwrap();
        assert_eq!((tag(&c, "Username"), tag(&c, "LogonDomain")), (Some("ann &amp; bob"), Some("CORP")));
        assert_eq!(tag(&c, "Password").map(unesc).as_deref(), Some("a<b>\"c'"));
        assert!(Eap { tls: true, ..Default::default() }.credentials().is_none());
        assert!(wifi_xml("x", 7, 4, &open, true, false).is_err());
    }
    /// Writes the samples to RE_EAP_DIR, to check them against Windows' schemas.
    #[test]
    #[ignore]
    fn eap_xml_files() {
        let Ok(dir) = std::env::var("RE_EAP_DIR") else { return };
        for (i, e) in samples().iter().enumerate() {
            std::fs::write(format!("{dir}\\wlan{i}.xml"), wifi_xml("Corp", [6, 8, 11][i], 4, e, true, true).unwrap()).unwrap();
            std::fs::write(format!("{dir}\\host{i}.xml"), e.config()).unwrap();
            std::fs::write(format!("{dir}\\user{i}.xml"), e.credentials().unwrap()).unwrap();
        }
    }
}
