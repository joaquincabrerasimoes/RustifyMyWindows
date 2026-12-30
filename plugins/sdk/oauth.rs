//! OAuth 2.0 for desktop plugins: authorization code + PKCE with a loopback redirect
//! (RFC 8252), refresh tokens kept with `secret.set` (DPAPI, per user). Needs `crate::http`,
//! `crate::json` and `crate::rpc`.
//!
//! The client ID (and, for Google, the client secret of a "Desktop app" client, which is not
//! secret) comes from the plugin's settings: see docs/plugins.md for registering one.
#![allow(dead_code)]

use crate::json::{self, Json};
use crate::rpc::Host;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub struct Provider {
    pub name: &'static str,
    pub auth_url: &'static str,
    pub token_url: &'static str,
    pub scopes: &'static str,
    /// Host name in the redirect URI: Google wants `127.0.0.1`, Microsoft `localhost`.
    pub redirect_host: &'static str,
    /// Extra query parameters of the sign-in page (`access_type=offline&prompt=consent`).
    pub extra: &'static str,
    pub client_id: String,
    pub client_secret: String,
}

const REFRESH_KEY: &str = "refresh_token";

/// The access token in memory: (token, expires at).
static ACCESS: Mutex<Option<(String, u64)>> = Mutex::new(None);

/// The last error was that the account has to sign in again (its text is in the user's language).
static SIGNED_OUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn signed_out(why: String) -> String {
    SIGNED_OUT.store(true, std::sync::atomic::Ordering::SeqCst);
    why
}
/// Whether that happened and nobody asked `was_signed_out` yet.
#[allow(dead_code)]
pub fn is_signed_out() -> bool {
    SIGNED_OUT.load(std::sync::atomic::Ordering::SeqCst)
}
/// Whether an error since the last call was that one.
#[allow(dead_code)]
pub fn was_signed_out() -> bool {
    SIGNED_OUT.swap(false, std::sync::atomic::Ordering::SeqCst)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn signed_in(host: &Host) -> bool {
    host.secret(REFRESH_KEY).is_some_and(|s| !s.is_empty())
}

pub fn sign_out(host: &Host) {
    host.set_secret(REFRESH_KEY, None);
    *ACCESS.lock().unwrap() = None;
}

/// After `sign_in`: keep who it is in the setting `account`. When Rusty Explorer says no (that account
/// is already signed in in another copy of the plugin) it signs out again, and that is the error.
pub fn signed_in_as(host: &Host, who: &str) -> Result<(), String> {
    host.try_set_setting("account", who).map_err(|e| {
        sign_out(host);
        host.set_setting("account", "");
        e
    })
}

/// A valid access token: the one in memory, or a new one from the stored refresh token.
pub fn access_token(host: &Host, p: &Provider) -> Result<String, String> {
    if let Some((t, exp)) = ACCESS.lock().unwrap().clone() {
        if exp > now() + 60 {
            return Ok(t);
        }
    }
    let Some(refresh) = host.secret(REFRESH_KEY).filter(|s| !s.is_empty()) else {
        return Err(signed_out(tf!("Not signed in to {0}", p.name)));
    };
    let mut form = vec![("client_id", p.client_id.as_str()), ("grant_type", "refresh_token"), ("refresh_token", refresh.as_str())];
    if !p.client_secret.is_empty() {
        form.push(("client_secret", p.client_secret.as_str()));
    }
    let j = token_call(p, &form)?;
    store(host, &j);
    Ok(j.str("access_token").unwrap_or("").to_string())
}

/// Forget the access token in memory (after a 401).
pub fn expire() {
    *ACCESS.lock().unwrap() = None;
}

fn token_call(p: &Provider, form: &[(&str, &str)]) -> Result<Json, String> {
    let body = crate::http::form(form);
    let r = crate::http::request("POST", p.token_url, &["Content-Type: application/x-www-form-urlencoded".into(), "Accept: application/json".into()], Some(body.as_bytes()))?;
    let j = json::parse(&r.text()).map_err(|e| tf!("{0} answered something unexpected: {1}", p.name, e))?;
    if !r.ok() || j.str("access_token").is_none() {
        let why = j.str("error_description").or(j.str("error")).unwrap_or("refused");
        if j.str("error") == Some("invalid_grant") {
            return Err(signed_out(tf!("{0} sign-in expired: sign in again ({1})", p.name, why)));
        }
        return Err(format!("{}: {why}", p.name));
    }
    SIGNED_OUT.store(false, std::sync::atomic::Ordering::SeqCst);
    Ok(j)
}

fn store(host: &Host, j: &Json) {
    let t = j.str("access_token").unwrap_or("").to_string();
    let exp = now() + j.num("expires_in").unwrap_or(3600.0) as u64;
    *ACCESS.lock().unwrap() = Some((t, exp));
    // some providers send a new refresh token with each refresh
    if let Some(r) = j.str("refresh_token").filter(|r| !r.is_empty()) {
        host.set_secret(REFRESH_KEY, Some(r));
    }
}

/// Sign in in the browser. Blocks until the browser comes back (5 minutes at most).
pub fn sign_in(host: &Host, p: &Provider) -> Result<(), String> {
    if p.client_id.trim().is_empty() {
        return Err(tf!("Set the client ID in this plugin's settings first (docs/plugins.md explains how to get one from {0}).", p.name));
    }
    // loopback listeners: localhost may be IPv6 or IPv4 in the browser, so both on one port
    let (listeners, port) = listen(p.redirect_host)?;
    let redirect = format!("http://{}:{}/", p.redirect_host, port);
    let verifier = base64url(&random(48));
    let challenge = base64url(&sha256(verifier.as_bytes()));
    let state = base64url(&random(16));
    let mut url = format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256",
        p.auth_url,
        crate::http::form_encode(p.client_id.trim()),
        crate::http::form_encode(&redirect),
        crate::http::form_encode(p.scopes),
        state,
        challenge
    );
    if !p.extra.is_empty() {
        url.push('&');
        url.push_str(p.extra);
    }
    host.open_url(&url)?;
    let deadline = Instant::now() + Duration::from_secs(300);
    let query = loop {
        if Instant::now() > deadline || host.stopping() {
            return Err(tr!("Sign-in was not finished in the browser").into());
        }
        let mut got = None;
        for l in &listeners {
            if let Ok((s, _)) = l.accept() {
                got = Some(s);
                break;
            }
        }
        let Some(mut s) = got else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let _ = s.set_nonblocking(false);
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let Some(q) = read_query(&mut s) else { continue };
        let params = parse_query(&q);
        let get = |k: &str| params.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
        if get("state").as_deref() != Some(state.as_str()) {
            respond(&mut s, tr!("This answer was not for Rusty Explorer."));
            continue;
        }
        if let Some(e) = get("error") {
            respond(&mut s, tr!("Sign-in was cancelled. You can close this tab."));
            return Err(format!("{}: {}", p.name, get("error_description").unwrap_or(e)));
        }
        respond(&mut s, tr!("Signed in. You can close this tab and go back to Rusty Explorer."));
        break params;
    };
    let code = query.iter().find(|(k, _)| k == "code").map(|(_, v)| v.clone()).ok_or(tr!("no code in the answer"))?;
    let mut form = vec![
        ("client_id", p.client_id.trim()),
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("code_verifier", verifier.as_str()),
        ("redirect_uri", redirect.as_str()),
    ];
    if !p.client_secret.is_empty() {
        form.push(("client_secret", p.client_secret.trim()));
    }
    let j = token_call(p, &form)?;
    if j.str("refresh_token").is_none() {
        return Err(tf!("{0} gave no refresh token: check the scopes (offline access)", p.name));
    }
    store(host, &j);
    Ok(())
}

fn listen(host: &str) -> Result<(Vec<TcpListener>, u16), String> {
    let first = if host == "localhost" { "[::1]:0" } else { "127.0.0.1:0" };
    let a = TcpListener::bind(first).or_else(|_| TcpListener::bind("127.0.0.1:0")).map_err(|e| tf!("could not listen for the browser: {0}", e))?;
    let port = a.local_addr().map_err(|e| e.to_string())?.port();
    let mut ls = vec![a];
    if host == "localhost" {
        if let Ok(b) = TcpListener::bind(("127.0.0.1", port)) {
            ls.push(b);
        }
    }
    for l in &ls {
        l.set_nonblocking(true).map_err(|e| e.to_string())?;
    }
    Ok((ls, port))
}

/// The query string of `GET /?a=b HTTP/1.1`.
fn read_query(s: &mut TcpStream) -> Option<String> {
    let mut buf = vec![0u8; 8192];
    let mut n = 0;
    while n < buf.len() {
        let k = s.read(&mut buf[n..]).ok()?;
        if k == 0 {
            break;
        }
        n += k;
        if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    let head = String::from_utf8_lossy(&buf[..n]).into_owned();
    let first = head.lines().next()?;
    let target = first.split(' ').nth(1)?;
    if target.starts_with("/favicon") {
        let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return None;
    }
    Some(target.split_once('?').map(|x| x.1).unwrap_or("").to_string())
}

pub fn parse_query(q: &str) -> Vec<(String, String)> {
    q.split('&')
        .filter(|x| !x.is_empty())
        .map(|kv| match kv.split_once('=') {
            Some((k, v)) => (crate::http::form_decode(k), crate::http::form_decode(v)),
            None => (crate::http::form_decode(kv), String::new()),
        })
        .collect()
}

fn respond(s: &mut TcpStream, text: &str) {
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>Rusty Explorer</title><body style=\"font:16px 'Segoe UI',sans-serif;margin:3em;color:#222\"><h2>Rusty Explorer</h2><p>{}</p></body>",
        text
    );
    let r = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {0}\r\nConnection: close\r\n\r\n{1}", body.len(), body);
    let _ = s.write_all(r.as_bytes());
}

// ------------------------------------------------------------------ crypto bits

#[link(name = "bcrypt")]
extern "system" {
    fn BCryptGenRandom(alg: isize, buf: *mut u8, len: u32, flags: u32) -> i32;
}

pub fn random(n: usize) -> Vec<u8> {
    let mut v = vec![0u8; n];
    // BCRYPT_USE_SYSTEM_PREFERRED_RNG
    unsafe { BCryptGenRandom(0, v.as_mut_ptr(), n as u32, 2) };
    v
}

pub fn base64url(b: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut o = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            o.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    o
}

/// Plain base64, with padding.
#[allow(dead_code)]
pub fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len() * 4 / 3 + 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            s.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut m = data.to_vec();
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0);
    }
    m.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in m.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    }
    let mut out = [0u8; 32];
    for i in 0..8 {
        out[i * 4..i * 4 + 4].copy_from_slice(&h[i].to_be_bytes());
    }
    out
}

/// A call to a JSON web API with the access token. After a 401 it gets a new token and tries
/// once more. Returns the status and the body (`Null` when empty); only transport failures and
/// sign-in problems are errors, so check the status (`api_error` words a failed one).
pub fn call(host: &Host, p: &Provider, method: &str, url: &str, headers: &[String], body: Option<&Json>) -> Result<(u32, Json), String> {
    let payload = body.map(|j| j.to_string());
    for attempt in 0..2 {
        let token = access_token(host, p)?;
        let mut h = vec![format!("Authorization: Bearer {0}", token), "Accept: application/json".to_string()];
        if payload.is_some() {
            h.push("Content-Type: application/json; charset=utf-8".into());
        }
        h.extend(headers.iter().cloned());
        let r = crate::http::request(method, url, &h, payload.as_deref().map(str::as_bytes))?;
        if r.status == 401 && attempt == 0 {
            expire();
            continue;
        }
        let text = r.text();
        let j = if text.trim().is_empty() { Json::Null } else { json::parse(&text).unwrap_or(Json::Str(text)) };
        return Ok((r.status, j));
    }
    Err(signed_out(tf!("{0} refused the sign-in: sign in again", p.name)))
}

/// Like `call`, for what isn't JSON: sends and gives back bytes. `auth` false for addresses that carry
/// their own permission (upload sessions).
#[allow(dead_code)]
pub fn bytes(host: &Host, p: &Provider, method: &str, url: &str, headers: &[String], body: Option<&[u8]>, auth: bool) -> Result<(u32, Vec<u8>), String> {
    for attempt in 0..2 {
        let mut h = headers.to_vec();
        if auth {
            h.push(format!("Authorization: Bearer {0}", access_token(host, p)?));
        }
        let r = crate::http::request(method, url, &h, body)?;
        if auth && r.status == 401 && attempt == 0 {
            expire();
            continue;
        }
        return Ok((r.status, r.body));
    }
    Err(signed_out(tf!("{0} refused the sign-in: sign in again", p.name)))
}

/// "Google: <message> (HTTP 403)" from a failed `call` (Google and Microsoft Graph both answer
/// `{"error": {"message": ...}}`).
pub fn api_error(p: &Provider, status: u32, j: &Json) -> String {
    let e = j.at("error");
    let msg = e.str("message").or(e.as_str()).or(j.str("error_description")).or(j.as_str()).unwrap_or(tr!("request refused"));
    format!("{}: {} (HTTP {status})", p.name, msg.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_and_base64url() {
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        assert_eq!(hex(&sha256(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        // RFC 7636 appendix B
        let v = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(base64url(&sha256(v.as_bytes())), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert_eq!(base64(b"f") + &base64(b"fo") + &base64(b"foo"), "Zg==Zm8=Zm9v");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
    }
}
