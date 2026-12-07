//! HTTPS GET with WinHTTP (no crates). Redirects are followed (GitHub sends release downloads to
//! its CDN).
#![allow(non_snake_case)]

use crate::ffi::{wz, BOOL, HANDLE};
use std::ffi::c_void;

#[link(name = "winhttp", kind = "raw-dylib")]
extern "system" {
    fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> HANDLE;
    fn WinHttpConnect(s: HANDLE, host: *const u16, port: u16, res: u32) -> HANDLE;
    fn WinHttpOpenRequest(c: HANDLE, verb: *const u16, path: *const u16, ver: *const u16, referrer: *const u16, accept: *const *const u16, flags: u32) -> HANDLE;
    fn WinHttpSetTimeouts(h: HANDLE, resolve: i32, connect: i32, send: i32, receive: i32) -> BOOL;
    fn WinHttpSendRequest(r: HANDLE, headers: *const u16, len: u32, opt: *const c_void, opt_len: u32, total: u32, ctx: usize) -> BOOL;
    fn WinHttpReceiveResponse(r: HANDLE, res: *mut c_void) -> BOOL;
    fn WinHttpQueryHeaders(r: HANDLE, level: u32, name: *const u16, buf: *mut c_void, len: *mut u32, index: *mut u32) -> BOOL;
    fn WinHttpQueryDataAvailable(r: HANDLE, n: *mut u32) -> BOOL;
    fn WinHttpReadData(r: HANDLE, buf: *mut c_void, n: u32, read: *mut u32) -> BOOL;
    fn WinHttpCloseHandle(h: HANDLE) -> BOOL;
}

const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

struct H(HANDLE);
impl Drop for H {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

fn last_error(what: &str) -> String {
    format!("{} failed (error {})", what, unsafe { crate::ffi::GetLastError() })
}

/// GET `url` (https only) with extra header lines; returns the body of a 200 response.
pub fn get(url: &str, headers: &[String]) -> Result<Vec<u8>, String> {
    let rest = url.strip_prefix("https://").ok_or_else(|| format!("not an https URL: {}", url))?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let agent = format!("RustifyMyWindows/{}", env!("CARGO_PKG_VERSION"));
    unsafe {
        let s = H(WinHttpOpen(wz(&agent).as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, std::ptr::null(), std::ptr::null(), 0));
        if s.0 == 0 {
            return Err(last_error("WinHttpOpen"));
        }
        WinHttpSetTimeouts(s.0, 15000, 15000, 30000, 60000);
        let c = H(WinHttpConnect(s.0, wz(host).as_ptr(), 443, 0));
        if c.0 == 0 {
            return Err(last_error("connecting to GitHub"));
        }
        let r = H(WinHttpOpenRequest(c.0, wz("GET").as_ptr(), wz(path).as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), WINHTTP_FLAG_SECURE));
        if r.0 == 0 {
            return Err(last_error("WinHttpOpenRequest"));
        }
        let hdr = wz(&headers.join("\r\n"));
        let (hp, hl) = if headers.is_empty() { (std::ptr::null(), 0) } else { (hdr.as_ptr(), u32::MAX) };
        if WinHttpSendRequest(r.0, hp, hl, std::ptr::null(), 0, 0, 0) == 0 || WinHttpReceiveResponse(r.0, std::ptr::null_mut()) == 0 {
            return Err(last_error("the request to GitHub"));
        }
        let (mut status, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, std::ptr::null(), &mut status as *mut u32 as *mut c_void, &mut n, std::ptr::null_mut());
        let mut body = Vec::new();
        loop {
            let mut avail = 0u32;
            if WinHttpQueryDataAvailable(r.0, &mut avail) == 0 {
                return Err(last_error("reading the response"));
            }
            if avail == 0 {
                break;
            }
            let start = body.len();
            body.resize(start + avail as usize, 0);
            let mut got = 0u32;
            if WinHttpReadData(r.0, body[start..].as_mut_ptr() as *mut c_void, avail, &mut got) == 0 {
                return Err(last_error("reading the response"));
            }
            body.truncate(start + got as usize);
        }
        if status != 200 {
            return Err(format!("GitHub answered HTTP {} for {}", status, url));
        }
        Ok(body)
    }
}
