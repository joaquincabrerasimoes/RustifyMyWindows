//! HTTP(S) with WinHTTP (no crates). Shared by the installer, Rusty Explorer and the plugins;
//! include with `#[path = ".../shared/http.rs"] mod http;`. Redirects are followed (GitHub
//! sends release downloads to its CDN). Self-contained: its own Win32 declarations.
#![allow(non_snake_case, dead_code)]

use std::ffi::c_void;

type HANDLE = isize;
type BOOL = i32;

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> HANDLE;
    fn WinHttpConnect(s: HANDLE, host: *const u16, port: u16, res: u32) -> HANDLE;
    fn WinHttpOpenRequest(c: HANDLE, verb: *const u16, path: *const u16, ver: *const u16, referrer: *const u16, accept: *const *const u16, flags: u32) -> HANDLE;
    fn WinHttpSetOption(h: HANDLE, option: u32, value: *const c_void, len: u32) -> BOOL;
    fn WinHttpSetTimeouts(h: HANDLE, resolve: i32, connect: i32, send: i32, receive: i32) -> BOOL;
    fn WinHttpSendRequest(r: HANDLE, headers: *const u16, len: u32, opt: *const c_void, opt_len: u32, total: u32, ctx: usize) -> BOOL;
    fn WinHttpReceiveResponse(r: HANDLE, res: *mut c_void) -> BOOL;
    fn WinHttpQueryHeaders(r: HANDLE, level: u32, name: *const u16, buf: *mut c_void, len: *mut u32, index: *mut u32) -> BOOL;
    fn WinHttpQueryDataAvailable(r: HANDLE, n: *mut u32) -> BOOL;
    fn WinHttpReadData(r: HANDLE, buf: *mut c_void, n: u32, read: *mut u32) -> BOOL;
    fn WinHttpCloseHandle(h: HANDLE) -> BOOL;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetLastError() -> u32;
}

const WINHTTP_ACCESS_TYPE_NO_PROXY: u32 = 1;
const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
const WINHTTP_QUERY_LOCATION: u32 = 33;
const WINHTTP_OPTION_REDIRECT_POLICY: u32 = 88;
const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

struct H(HANDLE);
impl Drop for H {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

fn wz(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// In words, and the number of Windows.
fn fail(what: &str) -> (String, u32) {
    let code = unsafe { GetLastError() };
    (tf!("{0} failed (error {1})", what, code), code)
}

/// User agent of every request: `RustifyMyWindows/<version>`.
static AGENT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
pub fn set_agent(a: &str) {
    let _ = AGENT.set(a.to_string());
}

pub struct Response {
    pub status: u32,
    /// Where a redirect that `once` didn't follow leads.
    pub location: String,
    pub body: Vec<u8>,
}
impl Response {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// Any request: `method` ("GET", "POST", "PATCH", "DELETE"...), extra header lines, an optional
/// body. https://, or http:// (for localhost). Every status is returned; errors are transport
/// failures.
pub fn request(method: &str, url: &str, headers: &[String], body: Option<&[u8]>) -> Result<Response, String> {
    send(method, url, headers, body, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, true).map_err(|e| e.0)
}
/// The same without following redirects, which would take the headers along to another server: for requests with a
/// key in them.
pub fn once(method: &str, url: &str, headers: &[String], body: Option<&[u8]>) -> Result<Response, String> {
    send(method, url, headers, body, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, false).map_err(|e| e.0)
}
/// GET, for who wants to know why it failed: the error is the number of Windows. `direct`: without the proxy that
/// is set in Windows.
pub fn get_or_code(url: &str, direct: bool) -> Result<Response, u32> {
    send("GET", url, &[], None, if direct { WINHTTP_ACCESS_TYPE_NO_PROXY } else { WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY }, true).map_err(|e| e.1)
}
fn send(method: &str, url: &str, headers: &[String], body: Option<&[u8]>, access: u32, follow: bool) -> Result<Response, (String, u32)> {
    let (secure, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err((tf!("not an http(s) URL: {0}", url), 0));
    };
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => (h, p.parse::<u16>().unwrap_or(443)),
        _ => (hostport, if secure { 443 } else { 80 }),
    };
    let agent = AGENT.get().cloned().unwrap_or_else(|| "RustifyMyWindows".into());
    unsafe {
        let s = H(WinHttpOpen(wz(&agent).as_ptr(), access, std::ptr::null(), std::ptr::null(), 0));
        if s.0 == 0 {
            return Err(fail("WinHttpOpen"));
        }
        WinHttpSetTimeouts(s.0, 15000, 15000, 30000, 60000);
        let c = H(WinHttpConnect(s.0, wz(host).as_ptr(), port, 0));
        if c.0 == 0 {
            return Err(fail(&tf!("connecting to {0}", host)));
        }
        let r = H(WinHttpOpenRequest(c.0, wz(method).as_ptr(), wz(path).as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), if secure { WINHTTP_FLAG_SECURE } else { 0 }));
        if r.0 == 0 {
            return Err(fail("WinHttpOpenRequest"));
        }
        if !follow {
            let never = 0u32;
            if WinHttpSetOption(r.0, WINHTTP_OPTION_REDIRECT_POLICY, &never as *const u32 as *const c_void, 4) == 0 {
                return Err(fail("WinHttpSetOption"));
            }
        }
        let hdr = wz(&headers.join("\r\n"));
        let (hp, hl) = if headers.is_empty() { (std::ptr::null(), 0) } else { (hdr.as_ptr(), u32::MAX) };
        let (bp, bl) = match body {
            Some(b) => (b.as_ptr() as *const c_void, b.len() as u32),
            None => (std::ptr::null(), 0),
        };
        if WinHttpSendRequest(r.0, hp, hl, bp, bl, bl, 0) == 0 || WinHttpReceiveResponse(r.0, std::ptr::null_mut()) == 0 {
            return Err(fail(&tf!("the request to {0}", host)));
        }
        let (mut status, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, std::ptr::null(), &mut status as *mut u32 as *mut c_void, &mut n, std::ptr::null_mut());
        let mut location = String::new();
        if !follow && (300..400).contains(&status) {
            let mut b = vec![0u16; 8192];
            let mut n = (b.len() * 2) as u32;
            if WinHttpQueryHeaders(r.0, WINHTTP_QUERY_LOCATION, std::ptr::null(), b.as_mut_ptr() as *mut c_void, &mut n, std::ptr::null_mut()) != 0 {
                location = String::from_utf16_lossy(&b[..n as usize / 2]);
            }
        }
        let mut out = Vec::new();
        loop {
            let mut avail = 0u32;
            if WinHttpQueryDataAvailable(r.0, &mut avail) == 0 {
                return Err(fail(tr!("reading the response")));
            }
            if avail == 0 {
                break;
            }
            let start = out.len();
            out.resize(start + avail as usize, 0);
            let mut got = 0u32;
            if WinHttpReadData(r.0, out[start..].as_mut_ptr() as *mut c_void, avail, &mut got) == 0 {
                return Err(fail(tr!("reading the response")));
            }
            out.truncate(start + got as usize);
        }
        Ok(Response { status, location, body: out })
    }
}

/// GET `url` with extra header lines; the body of a 200 response, anything else is an error.
pub fn get(url: &str, headers: &[String]) -> Result<Vec<u8>, String> {
    let r = request("GET", url, headers, None)?;
    if r.status != 200 {
        let host = url.split('/').nth(2).unwrap_or(url);
        return Err(tf!("{0} answered HTTP {1} for {2}", host, r.status, url));
    }
    Ok(r.body)
}

/// `application/x-www-form-urlencoded` encoding of one value.
pub fn form_encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            _ => o.push_str(&format!("%{:02X}", b)),
        }
    }
    o
}

/// `a=1&b=2` from pairs.
pub fn form(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", form_encode(k), form_encode(v))).collect::<Vec<_>>().join("&")
}

/// Decode `%XX` and `+` (query strings).
pub fn form_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_encoding() {
        assert_eq!(form(&[("a b", "x&y=z"), ("k", "é")]), "a%20b=x%26y%3Dz&k=%C3%A9");
        assert_eq!(form_decode("a%20b+c%3D%C3%A9"), "a b c=é");
        assert_eq!(form_decode("bad%zz%4"), "bad%zz%4");
    }
}
