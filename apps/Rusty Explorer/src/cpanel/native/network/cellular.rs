//! Mobile broadband: the modem and its SIM, access points (APN) through the Mobile
//! Broadband API (mbnapi.h), eSIM profiles through Windows.Networking.NetworkOperators.
//! The page only shows on a PC with a modem.
use super::*;
use std::sync::atomic::{AtomicU32, Ordering};

const NS: &str = "http://www.microsoft.com/networking/WWAN/profile/v1";
const MBN: [&str; 2] = ["bdfee05b-4418-11dd-90ed-001c257ccff1", "bdfee05a-4418-11dd-90ed-001c257ccff1"];

#[link(name = "oleaut32", kind = "raw-dylib")]
extern "system" {
    fn SafeArrayGetLBound(a: *mut c_void, dim: u32, v: *mut i32) -> HRESULT;
    fn SafeArrayGetUBound(a: *mut c_void, dim: u32, v: *mut i32) -> HRESULT;
    fn SafeArrayGetElement(a: *mut c_void, index: *const i32, v: *mut c_void) -> HRESULT;
    fn SafeArrayDestroy(a: *mut c_void) -> HRESULT;
}
type GetPtr = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
type GetU32 = unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT;
type TakeStr = unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT;

fn hr(e: HRESULT) -> Done {
    if e >= 0 { Ok(()) } else { Err(error_text(e as u32)) }
}
/// The interfaces of a SAFEARRAY of them, which is freed.
unsafe fn array(a: *mut c_void, want: &GUID) -> Vec<Com> {
    let (mut lo, mut hi, mut v) = (0i32, -1i32, vec![]);
    if a.is_null() {
        return v;
    }
    if SafeArrayGetLBound(a, 1, &mut lo) == 0 && SafeArrayGetUBound(a, 1, &mut hi) == 0 {
        for i in lo..=hi.min(lo.saturating_add(255)) {
            let mut p: *mut c_void = std::ptr::null_mut();
            if SafeArrayGetElement(a, &i, &mut p as *mut _ as *mut c_void) == 0 && !p.is_null() {
                // the element was given its own reference
                v.extend(Com(p).query(want));
            }
        }
    }
    SafeArrayDestroy(a);
    v
}
fn object(o: &Com, slot: usize) -> Option<Com> {
    let mut p: *mut c_void = std::ptr::null_mut();
    (unsafe { o.f::<GetPtr>(slot)(o.0, &mut p) } == 0 && !p.is_null()).then(|| Com(p))
}
fn text(o: &Com, slot: usize) -> String {
    let mut p: *mut c_void = std::ptr::null_mut();
    if unsafe { o.f::<GetPtr>(slot)(o.0, &mut p) } != 0 || p.is_null() {
        return String::new();
    }
    let s = unsafe { from_ptr(p as *const u16) };
    unsafe { SysFreeString(p as *mut u16) };
    s
}
fn number(o: &Com, slot: usize) -> Option<u32> {
    let mut v = 0;
    (unsafe { o.f::<GetU32>(slot)(o.0, &mut v) } == 0).then_some(v)
}
fn create(clsid: &str, want: &str) -> Option<Com> {
    let mut p: *mut c_void = std::ptr::null_mut();
    (unsafe { CoCreateInstance(&iid(clsid), std::ptr::null_mut(), CLSCTX_ALL, &iid(want), &mut p) } == 0 && !p.is_null()).then(|| Com(p))
}
fn interface() -> Option<Com> {
    let m = create(MBN[0], "dcbbbab6-201b-4bbb-aaee-338e368af6fa")?;
    let mut a: *mut c_void = std::ptr::null_mut();
    unsafe {
        if m.f::<GetPtr>(4)(m.0, &mut a) != 0 {
            return None;
        }
        array(a, &iid("dcbbbab6-2001-4bbb-aaee-338e368af6fa")).into_iter().next()
    }
}
fn profile_manager() -> Option<Com> {
    create(MBN[1], "dcbbbab6-200f-4bbb-aaee-338e368af6fa")
}
fn profiles(m: &Com, i: &Com) -> Vec<(Com, String)> {
    type Get = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT;
    let mut a: *mut c_void = std::ptr::null_mut();
    unsafe {
        if m.f::<Get>(3)(m.0, i.0, &mut a) != 0 {
            return vec![];
        }
        array(a, &iid("dcbbbab6-2010-4bbb-aaee-338e368af6fa")).into_iter().map(|p| { let x = text(&p, 3); (p, x) }).filter(|x| !x.1.is_empty()).collect()
    }
}

#[derive(Clone, Default, Debug, PartialEq)]
struct Apn {
    name: String,
    apn: String,
    user: String,
    /// index in AUTH
    auth: usize,
    default: bool,
    /// Made by the user: the others came with the SIM or the operator.
    mine: bool,
}
const AUTH: [(&str, &str); 4] = [("None", "NONE"), ("PAP", "PAP"), ("CHAP", "CHAP"), ("MS-CHAP v2", "MsCHAPv2")];
fn parse_apn(x: &str) -> Apn {
    let get = |n: &str| tag(x, n).map(unesc).unwrap_or_default();
    Apn {
        name: get("Name"),
        apn: get("AccessString"),
        user: get("UserName"),
        auth: AUTH.iter().position(|a| a.1 == get("AuthProtocol")).unwrap_or(0),
        default: get("IsDefault") == "true",
        mine: get("ProfileCreationType") == "UserProvisioned",
    }
}
/// Profile XML of an access point for the SIM in use (WWAN_profile_v1.xsd).
fn apn_xml(a: &Apn, password: &str, subscriber: &str, iccid: &str) -> String {
    let login = if a.user.is_empty() { String::new() } else { format!("<UserLogonCred><UserName>{}</UserName><Password>{}</Password></UserLogonCred>", esc(&a.user), esc(password)) };
    let sim = if iccid.is_empty() { String::new() } else { format!("<SimIccID>{}</SimIccID>", esc(iccid)) };
    format!("<?xml version=\"1.0\"?><MBNProfile xmlns=\"{NS}\"><Name>{}</Name><IsDefault>{}</IsDefault><ProfileCreationType>UserProvisioned</ProfileCreationType><SubscriberID>{}</SubscriberID>{sim}<ConnectionMode>auto-home</ConnectionMode><Context><AccessString>{}</AccessString>{login}<Compression>DISABLE</Compression><AuthProtocol>{}</AuthProtocol></Context></MBNProfile>", esc(&a.name), a.default, esc(subscriber), esc(&a.apn), AUTH[a.auth.min(3)].1)
}
fn check_apn(a: &Apn) -> Done {
    if a.name.is_empty() || a.name.chars().count() > 255 {
        return Err(tr!("Enter a name for the access point.").into());
    }
    if a.apn.is_empty() || a.apn.len() > 100 || a.apn.contains(char::is_whitespace) {
        return Err(tr!("Enter the access point name (APN) your operator gives, for example internet.").into());
    }
    if a.auth != 0 && a.user.is_empty() {
        return Err(tr!("This type of sign-in needs a user name.").into());
    }
    Ok(())
}

#[derive(Clone, Default)]
struct EProfile {
    id: String,
    name: String,
    provider: String,
    on: bool,
}
#[derive(Clone, Default)]
struct ESim {
    eid: String,
    list: Vec<EProfile>,
}
#[derive(Clone, Default)]
struct Cell {
    present: bool,
    ready: u32,
    props: Vec<(&'static str, String)>,
    subscriber: String,
    iccid: String,
    /// 1 activated, 2 activating
    state: u32,
    used: String,
    apns: Vec<Apn>,
    esims: Vec<ESim>,
}
fn ready_text(r: u32) -> &'static str {
    match r {
        0 => tr!("The modem is off"),
        1 => tr!("Ready"),
        2 => tr!("No SIM card"),
        3 => tr!("The SIM card doesn't work"),
        4 => tr!("The modem has a problem"),
        5 => tr!("The SIM card isn't activated"),
        6 => tr!("The SIM card is locked with a PIN"),
        7 => tr!("The SIM card is blocked"),
        8 => tr!("The eSIM has no profile"),
        _ => tr!("Unknown"),
    }
}
fn read() -> Cell {
    let mut c = Cell::default();
    if let Some(i) = interface() {
        c.present = true;
        c.ready = number(&i, 6).unwrap_or(u32::MAX);
        if let Some(s) = object(&i, 5) {
            (c.subscriber, c.iccid) = (text(&s, 3), text(&s, 4));
        }
        if let Some(r) = unsafe { i.query(&iid("dcbbbab6-2009-4bbb-aaee-338e368af6fa")) } {
            let state = match number(&r, 3) {
                Some(1) => tr!("Not registered"),
                Some(2) => tr!("Searching"),
                Some(3) => tr!("On your operator's network"),
                Some(4) => tr!("Roaming"),
                Some(5) => tr!("On a partner's network"),
                Some(6) => tr!("Refused by the network"),
                _ => "",
            };
            c.props.push((tr!("Operator"), text(&r, 6)));
            c.props.push((tr!("Network"), state.into()));
        }
        if let Some(k) = object(&i, 13) {
            type State = unsafe extern "system" fn(*mut c_void, *mut u32, *mut *mut u16) -> HRESULT;
            let mut p: *mut u16 = std::ptr::null_mut();
            unsafe {
                if k.f::<State>(7)(k.0, &mut c.state, &mut p) == 0 && !p.is_null() {
                    c.used = from_ptr(p);
                    SysFreeString(p);
                }
            }
        }
        if let Some(m) = profile_manager() {
            c.apns = profiles(&m, &i).iter().map(|p| parse_apn(&p.1)).collect();
        }
    }
    if let Some(m) = winrt::factory("Windows.Networking.NetworkOperators.MobileBroadbandModem", &iid("f99ed637-d6f1-4a78-8cbc-6421a65063c8")).and_then(|s| winrt::get_obj(&s, 8)) {
        if let Some(d) = winrt::get_obj(&m, 7) {
            for (name, slot) in [(tr!("Manufacturer"), 7), (tr!("Model"), 8), (tr!("Firmware"), 9), ("IMEI", 13)] {
                c.props.push((name, winrt::get_string(&d, slot)));
            }
        }
        if let Some(n) = winrt::get_obj(&m, 15) {
            c.props.push((tr!("APN in use"), winrt::get_string(&n, 11)));
        }
    }
    c.props.push((tr!("SIM card number (ICCID)"), c.iccid.clone()));
    c.props.push((tr!("Subscriber (IMSI)"), c.subscriber.clone()));
    c.props.retain(|p| !p.1.is_empty());
    c.esims = esims().iter().map(|e| ESim {
        eid: winrt::get_string(e, 7),
        list: eprofiles(e).iter().map(|p| EProfile {
            id: winrt::get_string(p, 9),
            name: winrt::get_string(p, 7),
            provider: winrt::get_string(p, 12),
            on: winrt::get_i32(p, 13) == Some(2),
        }).collect(),
    }).collect();
    c
}
fn save_apn(a: &Apn, password: &str, old: Option<&str>) -> Done {
    let i = interface().ok_or(tr!("The modem isn't available."))?;
    let m = profile_manager().ok_or(tr!("The modem isn't available."))?;
    let s = object(&i, 5).ok_or(tr!("The SIM card can't be read."))?;
    let x = wz(&apn_xml(a, password, &text(&s, 3), &text(&s, 4)));
    match old {
        Some(name) => {
            let p = profiles(&m, &i).into_iter().find(|p| parse_apn(&p.1).name == name).ok_or(tr!("The access point is gone."))?.0;
            hr(unsafe { p.f::<TakeStr>(4)(p.0, x.as_ptr()) })
        }
        None => hr(unsafe { m.f::<TakeStr>(5)(m.0, x.as_ptr()) }),
    }
}
fn delete_apn(name: &str) -> Done {
    let i = interface().ok_or(tr!("The modem isn't available."))?;
    let m = profile_manager().ok_or(tr!("The modem isn't available."))?;
    let p = profiles(&m, &i).into_iter().find(|p| parse_apn(&p.1).name == name).ok_or(tr!("The access point is gone."))?.0;
    type Delete = unsafe extern "system" fn(*mut c_void) -> HRESULT;
    hr(unsafe { p.f::<Delete>(5)(p.0) })
}
/// Connect with an access point, or disconnect (None), and wait for it.
fn connect(profile: Option<&str>) -> Done {
    let i = interface().ok_or(tr!("The modem isn't available."))?;
    let k = object(&i, 13).ok_or(tr!("The modem isn't available."))?;
    type Connect = unsafe extern "system" fn(*mut c_void, i32, *const u16, *mut u32) -> HRESULT;
    let mut id = 0u32;
    hr(match profile {
        Some(p) => unsafe { k.f::<Connect>(5)(k.0, 0 /*a saved profile*/, wz(p).as_ptr(), &mut id) },
        None => unsafe { k.f::<GetU32>(6)(k.0, &mut id) },
    })?;
    for _ in 0..60 {
        std::thread::sleep(std::time::Duration::from_millis(500));
        type State = unsafe extern "system" fn(*mut c_void, *mut u32, *mut *mut u16) -> HRESULT;
        let (mut s, mut p) = (0u32, std::ptr::null_mut::<u16>());
        unsafe {
            k.f::<State>(7)(k.0, &mut s, &mut p);
            SysFreeString(p);
        }
        if (s == 1) == profile.is_some() && s != 2 && s != 4 {
            return Ok(());
        }
    }
    Err(tr!("The mobile network doesn't answer. Check the access point.").into())
}

// ---- eSIM
const IID_ADDED: GUID = iid("f99b94ba-d4d0-5c43-b174-ffd7e6e5131c");
/// TypedEventHandler<ESimWatcher, ESimAddedEventArgs> that keeps the eSIMs it is given.
#[repr(C)]
struct Added {
    vt: *const [usize; 4],
    rc: AtomicU32,
    found: Arc<Mutex<Vec<usize>>>,
}
impl Added {
    fn new(found: Arc<Mutex<Vec<usize>>>) -> Com {
        static VT: std::sync::OnceLock<[usize; 4]> = std::sync::OnceLock::new();
        let vt = VT.get_or_init(|| [Self::query as *const () as usize, Self::add_ref as *const () as usize, Self::release as *const () as usize, Self::invoke as *const () as usize]);
        Com(Box::into_raw(Box::new(Added { vt, rc: AtomicU32::new(1), found })) as *mut c_void)
    }
    unsafe extern "system" fn query(this: *mut Added, want: *const GUID, out: *mut *mut c_void) -> HRESULT {
        const UNKNOWN: GUID = iid("00000000-0000-0000-c000-000000000046");
        const AGILE: GUID = iid("94ea2b94-e9cc-49e0-c0ff-ee64ca8f5b90");
        if [UNKNOWN, AGILE, IID_ADDED].contains(&*want) {
            Self::add_ref(this);
            *out = this as *mut c_void;
            0
        } else {
            *out = std::ptr::null_mut();
            0x8000_4002u32 as HRESULT // E_NOINTERFACE
        }
    }
    unsafe extern "system" fn add_ref(this: *mut Added) -> u32 {
        (*this).rc.fetch_add(1, Ordering::Relaxed) + 1
    }
    unsafe extern "system" fn release(this: *mut Added) -> u32 {
        let n = (*this).rc.fetch_sub(1, Ordering::AcqRel) - 1;
        if n == 0 {
            drop(Box::from_raw(this));
        }
        n
    }
    unsafe extern "system" fn invoke(this: *mut Added, _sender: *mut c_void, args: *mut c_void) -> HRESULT {
        if !args.is_null() {
            let mut p: *mut c_void = std::ptr::null_mut();
            let get: GetPtr = vfn(args, 6);
            if get(args, &mut p) == 0 && !p.is_null() {
                (*this).found.lock().unwrap_or_else(|e| e.into_inner()).push(p as usize);
            }
        }
        0
    }
}
/// The eSIMs of this PC. Needs a multithreaded apartment.
fn esims() -> Vec<Com> {
    let Some(w) = winrt::factory("Windows.Networking.NetworkOperators.ESimManager", &iid("0bfa2c0c-df88-4631-bf04-c12e281b3962")).and_then(|s| winrt::get_obj(&s, 7)) else { return vec![] };
    let found = Arc::new(Mutex::new(vec![]));
    let h = Added::new(found.clone());
    type Add = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> HRESULT;
    type Remove = unsafe extern "system" fn(*mut c_void, i64) -> HRESULT;
    type Call = unsafe extern "system" fn(*mut c_void) -> HRESULT;
    let mut token = 0i64;
    unsafe {
        if w.f::<Add>(9)(w.0, h.0, &mut token) != 0 {
            return vec![];
        }
        if w.f::<Call>(7)(w.0) == 0 {
            // until the enumeration is complete, 5 seconds at most
            for _ in 0..100 {
                if winrt::get_i32(&w, 6) != Some(1) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            w.f::<Call>(8)(w.0);
        }
        w.f::<Remove>(10)(w.0, token);
    }
    let v = std::mem::take(&mut *found.lock().unwrap_or_else(|e| e.into_inner()));
    v.into_iter().map(|p| Com(p as *mut c_void)).collect()
}
fn eprofiles(e: &Com) -> Vec<Com> {
    // test and provisioning profiles aren't for people
    winrt::get_obj(e, 12).map(|v| winrt::vector_items(&v)).unwrap_or_default().into_iter().filter(|p| winrt::get_i32(p, 6) == Some(0)).collect()
}
fn esim_result(r: Option<Com>) -> Done {
    let why = match r.as_ref().and_then(|r| winrt::get_i32(r, 6)) {
        Some(0) => return Ok(()),
        Some(1) => tr!("Windows only lets your operator's app change this eSIM. Use Windows Settings."),
        Some(2 | 15) => tr!("The profile wasn't found. Check the activation code."),
        Some(3) => tr!("The policy of the eSIM doesn't allow it."),
        Some(4) => tr!("The eSIM has no room for another profile."),
        Some(5) => tr!("The operator's server had a problem."),
        Some(6) => tr!("The operator's server can't be reached. Check the internet connection."),
        Some(7) => tr!("Nobody confirmed it in time."),
        Some(8 | 14) => tr!("The confirmation code isn't right."),
        Some(9) => tr!("Too many wrong confirmation codes."),
        Some(10) => tr!("The eSIM was removed."),
        Some(11) => tr!("The eSIM is busy: try again in a moment."),
        _ => tr!("The eSIM can't be changed now. If it happens again, use Windows Settings."),
    };
    Err(why.into())
}
fn find_esim(eid: &str) -> Result<Com, String> {
    esims().into_iter().find(|e| winrt::get_string(e, 7) == eid).ok_or(tr!("The eSIM isn't available.").into())
}
fn esim_change(eid: &str, id: &str, what: u32, name: &str) -> Done {
    let e = find_esim(eid)?;
    let p = eprofiles(&e).into_iter().find(|p| winrt::get_string(p, 9) == id).ok_or(tr!("The profile is gone."))?;
    let op = match what {
        E_USE => winrt::get_obj(&p, if winrt::get_i32(&p, 13) == Some(2) { 14 } else { 15 }),
        E_NAME => winrt::get_obj_with(&p, 16, HStr::new(name).0),
        _ => winrt::get_obj_with(&e, 13, HStr::new(id).0),
    };
    esim_result(winrt::await_obj(op, 120_000))
}
/// What the activation code brings: the operator and whether it asks for a confirmation code.
fn esim_offer(eid: &str, activation: &str) -> Result<(Com, String, bool), String> {
    let e = find_esim(eid)?;
    let r = winrt::await_obj(winrt::get_obj_with(&e, 14, HStr::new(activation).0), 120_000);
    if let Some(r) = &r {
        esim_result(winrt::get_obj(r, 6))?;
    }
    let m = r.and_then(|r| winrt::get_obj(&r, 7)).ok_or(tr!("The operator's server doesn't answer."))?;
    let (who, asks) = (winrt::get_string(&m, 11), winrt::get_bool(&m, 6) == Some(true));
    Ok((m, who, asks))
}
fn esim_install(eid: &str, activation: &str, confirmation: &str) -> Done {
    let (m, _, asks) = esim_offer(eid, activation)?;
    if asks && confirmation.is_empty() {
        return Err(tr!("Your operator asks for a confirmation code too: add the profile again with it.").into());
    }
    let op = if asks { winrt::get_obj_with(&m, 15, HStr::new(confirmation).0) } else { winrt::get_obj(&m, 14) }.ok_or(tr!("The profile can't be installed."))?;
    // an operation with progress has its result in slot 10
    if !winrt::wait(&op, 600_000) {
        return Err(tr!("The profile couldn't be installed.").into());
    }
    esim_result(winrt::get_obj(&op, 10))
}

const M_ADD: u32 = 5000;
const M_CONNECT: u32 = 5001;
const M_EDIT: u32 = 5002;
const M_REMOVE: u32 = 5003;
const M_REFRESH: u32 = 5004;
const E_USE: u32 = 5010;
const E_NAME: u32 = 5011;
const E_DELETE: u32 = 5012;
const M_ROW: u32 = 5100;
/// Rows of an eSIM: its number * 100, then its profiles and the one to add another.
const E_ROW: u32 = 6000;
const E_ADD: u32 = 99;

pub struct Mobile {
    ad: Adapters,
    c: Ctx<Cell>,
    open: Option<String>,
}
impl Mobile {
    pub fn new(hwnd: HWND, ad: Adapters) -> Mobile {
        Mobile { ad, c: Ctx::new(hwnd, || mta(read).unwrap_or_default()), open: None }
    }
}
impl Native for Mobile {
    fn draw(&self, p: &mut Pen) {
        self.ad.draw(p);
        p.section(tr!("Mobile network"));
        if !self.c.head(p) {
            return;
        }
        let g = self.c.data.get();
        let Some(c) = g.as_ref() else { return };
        let free = !self.c.busy();
        if !c.present {
            return p.para(tr!("The modem isn't available. It may be off."), p.t.dim);
        }
        let st = match c.state {
            1 if c.used.is_empty() => tr!("Connected").to_string(),
            1 => tf!("Connected with {0}", c.used),
            2 => tr!("Connecting").into(),
            _ => ready_text(c.ready).into(),
        };
        p.native_row(tr!("Status"), &st, 0, Ctl::Button(tr!("Refresh").into()), free, M_REFRESH);
        for (k, v) in &c.props {
            p.kv(k, v);
        }
        p.section(tr!("Access points (APN)"));
        p.native_row(tr!("Add an access point"), tr!("Only when your operator asks for it: the SIM card usually brings its own"), 0, Ctl::Button(tr!("Add APN").into()), free && !c.subscriber.is_empty(), M_ADD);
        for (i, a) in c.apns.iter().enumerate() {
            let using = c.state == 1 && c.used == a.name;
            let d = format!("{}{}{}", if using { "Connected  \u{2022}  " } else { "" }, if a.apn.is_empty() { tr!("Automatic") } else { &a.apn }, if a.default { "  \u{2022}  default" } else { "" });
            p.nav_row(&a.name, &d, 0, Hot::Native(M_ROW + i as u32, false));
            if self.open.as_ref() != Some(&a.name) {
                continue;
            }
            p.native_row(if using { tr!("Disconnect") } else { tr!("Connect with this access point") }, "", 1, Ctl::Button(if using { tr!("Disconnect") } else { tr!("Connect") }.into()), free && (using || c.ready == 1), M_CONNECT);
            if a.mine {
                p.native_row(tr!("Edit"), "", 1, Ctl::Button(tr!("Edit").into()), free, M_EDIT);
                p.native_row(tr!("Remove this access point"), "", 1, Ctl::Button(tr!("Remove").into()), free && !using, M_REMOVE);
            }
        }
        for (n, e) in c.esims.iter().enumerate().take(9) {
            let base = E_ROW + n as u32 * 100;
            p.section(tr!("eSIM profiles"));
            p.kv("EID", &e.eid);
            p.native_row(tr!("Add an eSIM profile"), tr!("With the activation code of your operator"), 0, Ctl::Button(tr!("Add profile").into()), free, base + E_ADD);
            for (i, q) in e.list.iter().enumerate().take(E_ADD as usize) {
                let name = if q.name.is_empty() { &q.provider } else { &q.name };
                p.nav_row(name, &format!("{}{}", if q.on { tr!("In use  •  ") } else { "" }, q.provider), 0, Hot::Native(base + i as u32, false));
                if self.open.as_ref() != Some(&q.id) {
                    continue;
                }
                p.native_row(tr!("Use this profile"), "", 1, Ctl::Switch(q.on), free, E_USE);
                p.native_row(tr!("Name"), "", 1, Ctl::Button(tr!("Rename").into()), free, E_NAME);
                p.native_row(tr!("Delete this profile"), "", 1, Ctl::Button(tr!("Delete").into()), free, E_DELETE);
            }
        }
        p.section(tr!("SIM PIN"));
        p.nav_row(tr!("Windows Settings"), tr!("The PIN of the SIM card, roaming and which connection is preferred are only there"), 0, Hot::Act(Action::WindowsSettings("ms-settings:network-cellular".into())));
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        if id < M_ADD {
            return self.ad.act(id, hwnd, x, y);
        }
        let Some(c) = self.c.data.get().clone() else { return };
        let toggle = |open: &mut Option<String>, k: &str| *open = if open.as_deref() == Some(k) { None } else { Some(k.to_string()) };
        let work = |f: Box<dyn FnOnce() -> Done + Send>| move || mta(f).unwrap_or(Err(tr!("Something went wrong.").into()));
        if id >= E_ROW {
            let (n, i) = ((id - E_ROW) / 100, (id - E_ROW) % 100);
            let Some(e) = c.esims.get(n as usize).cloned() else { return };
            if i != E_ADD {
                if let Some(q) = e.list.get(i as usize) {
                    toggle(&mut self.open, &q.id);
                }
                return;
            }
            let Some(r) = dialogs::form(hwnd, tr!("Add an eSIM profile"), tr!("The activation code is the text of the QR code your operator gives you. It starts with LPA:1$."), vec![Field::text(tr!("Activation code"), ""), Field::text(tr!("Confirmation code (only if your operator gave you one)"), "")], tr!("Add")) else { return };
            let (code, conf) = (r[0].text().trim().to_string(), r[1].text().trim().to_string());
            if !activation_ok(&code) {
                return dialogs::error(hwnd, tr!("This isn't an activation code. It looks like LPA:1$server$code."));
            }
            return self.c.run(tr!("Downloading the eSIM profile..."), work(Box::new(move || esim_install(&e.eid, &code, &conf))));
        }
        if id >= M_ROW {
            if let Some(a) = c.apns.get((id - M_ROW) as usize) {
                toggle(&mut self.open, &a.name);
            }
            return;
        }
        if (E_USE..=E_DELETE).contains(&id) {
            let Some((eid, q)) = c.esims.iter().find_map(|e| e.list.iter().find(|q| self.open.as_ref() == Some(&q.id)).map(|q| (e.eid.clone(), q.clone()))) else { return };
            let mut name = String::new();
            if id == E_NAME {
                let Some(r) = dialogs::form(hwnd, tr!("Rename"), "", vec![Field::text(tr!("Name"), &q.name)], tr!("Save")) else { return };
                name = r[0].text().trim().to_string();
            } else if id == E_DELETE && !dialogs::confirm(hwnd, tr!("Delete the eSIM profile"), &tf!("Do you want to delete {0}? You may need a new activation code from your operator to add it again.", if q.name.is_empty() { &q.provider } else { &q.name })) {
                return;
            }
            return self.c.run(tr!("Changing the eSIM..."), work(Box::new(move || esim_change(&eid, &q.id, id, &name))));
        }
        let cur = c.apns.iter().find(|a| self.open.as_ref() == Some(&a.name)).cloned();
        match (id, cur) {
            (M_REFRESH, _) => self.c.run("", || Ok(())),
            (M_CONNECT, Some(a)) => {
                let on = !(c.state == 1 && c.used == a.name);
                self.c.run(if on { tr!("Connecting...") } else { tr!("Disconnecting...") }, work(Box::new(move || connect(on.then_some(a.name.as_str())))));
            }
            (M_REMOVE, Some(a)) => {
                if dialogs::confirm(hwnd, tr!("Remove the access point"), &tf!("Do you want to remove {0}?", a.name)) {
                    self.c.run(tr!("Removing the access point..."), work(Box::new(move || delete_apn(&a.name))));
                }
            }
            (M_ADD | M_EDIT, cur) => {
                let old = if id == M_EDIT { cur.map(|a| a.name) } else { None };
                let mut a = old.as_ref().and_then(|n| c.apns.iter().find(|a| a.name == *n)).cloned().unwrap_or_default();
                let mut password;
                loop {
                    let mut f = vec![Field::text(tr!("Access point (APN)"), &a.apn), Field::text(tr!("User name (optional)"), &a.user), Field::password(tr!("Password (optional)"), ""), Field::choice(tr!("Type of sign-in"), AUTH.iter().map(|a| a.0.to_string()).collect(), a.auth), Field::check(tr!("Use it by default"), a.default)];
                    if old.is_none() {
                        f.push(Field::text(tr!("Name"), &a.name));
                    }
                    let Some(r) = dialogs::form(hwnd, old.as_deref().unwrap_or(tr!("Add an access point")), "", f, tr!("Save")) else { return };
                    (a.apn, a.user, password, a.auth, a.default) = (r[0].text().trim().to_string(), r[1].text().trim().to_string(), r[2].text(), r[3].index(), r[4].bool());
                    if let Some(n) = r.get(5) {
                        a.name = n.text().trim().to_string();
                    }
                    let taken = old.is_none() && c.apns.iter().any(|o| o.name.eq_ignore_ascii_case(&a.name));
                    match check_apn(&a) {
                        Ok(()) if taken => dialogs::error(hwnd, tr!("There is already an access point with this name.")),
                        Ok(()) => break,
                        Err(e) => dialogs::error(hwnd, &e),
                    }
                }
                self.c.run(tr!("Saving the access point..."), work(Box::new(move || save_apn(&a, &password, old.as_deref()))));
            }
            _ => {}
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}
/// `LPA:1$server$matching id[$..]` (GSMA SGP.22).
fn activation_ok(s: &str) -> bool {
    let mut p = s.split('$');
    p.next() == Some("LPA:1") && p.next().is_some_and(|h| h.contains('.') && !h.contains(char::is_whitespace)) && p.next().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apn_profile_xml() {
        let a = Apn { name: "Work & home".into(), apn: "internet".into(), user: "ann".into(), auth: 2, default: true, mine: true };
        let x = apn_xml(&a, "p<w", "214070000000000", "8934070000000000000");
        assert_eq!(parse_apn(&x), a);
        assert_eq!((tag(&x, "Password"), tag(&x, "SimIccID")), (Some("p&lt;w"), Some("8934070000000000000")));
        assert!(check_apn(&a).is_ok() && check_apn(&Apn { apn: "a b".into(), ..a }).is_err());
        assert!(!apn_xml(&Apn::default(), "", "1", "").contains("UserLogonCred"));
    }
    #[test]
    fn activation_codes() {
        assert!(activation_ok("LPA:1$smdp.example.com$ABC-123") && activation_ok("LPA:1$smdp.example.com$$1.3.6"));
        assert!(!activation_ok("https://example.com") && !activation_ok("LPA:1$x"));
    }
}
