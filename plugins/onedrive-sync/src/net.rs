//! HTTPS for file contents (WinHTTP): bodies are streamed to and from disk, redirects are not
//! followed (OneDrive sends downloads to another server, which must not see the access token).
//! `shared/http.rs` keeps whole bodies in memory, which is fine for everything else.
#![allow(non_snake_case)]

use std::ffi::c_void;
use std::sync::OnceLock;

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> isize;
    fn WinHttpConnect(s: isize, host: *const u16, port: u16, res: u32) -> isize;
    fn WinHttpOpenRequest(c: isize, verb: *const u16, path: *const u16, ver: *const u16, referrer: *const u16, accept: *const *const u16, flags: u32) -> isize;
    fn WinHttpSetTimeouts(h: isize, resolve: i32, connect: i32, send: i32, receive: i32) -> i32;
    fn WinHttpSetOption(h: isize, option: u32, buf: *const c_void, len: u32) -> i32;
    fn WinHttpSendRequest(r: isize, headers: *const u16, len: u32, opt: *const c_void, opt_len: u32, total: u32, ctx: usize) -> i32;
    fn WinHttpWriteData(r: isize, buf: *const c_void, n: u32, written: *mut u32) -> i32;
    fn WinHttpReceiveResponse(r: isize, res: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(r: isize, level: u32, name: *const u16, buf: *mut c_void, len: *mut u32, index: *mut u32) -> i32;
    fn WinHttpReadData(r: isize, buf: *mut c_void, n: u32, read: *mut u32) -> i32;
    fn WinHttpCloseHandle(h: isize) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetLastError() -> u32;
}

const ACCESS_AUTOMATIC_PROXY: u32 = 4;
const FLAG_SECURE: u32 = 0x0080_0000;
const OPTION_REDIRECT_POLICY: u32 = 88;
const REDIRECT_NEVER: u32 = 0;
const QUERY_STATUS_NUMBER: u32 = 19 | 0x2000_0000;
const QUERY_CUSTOM: u32 = 65535;

struct H(isize);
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

fn fail(what: &str) -> String {
    tf!("{0} failed (error {1})", what, unsafe { GetLastError() })
}

pub struct Reply {
    pub status: u32,
    /// Seconds the server asked to wait.
    pub retry_after: Option<u64>,
    pub location: Option<String>,
    /// Empty when the body went to the sink.
    pub body: Vec<u8>,
}
impl Reply {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// Gets the body of a successful answer in pieces.
pub type Sink<'a> = &'a mut dyn FnMut(&[u8]) -> Result<(), String>;

/// One session for the whole process, so connections are reused.
fn session() -> isize {
    static S: OnceLock<isize> = OnceLock::new();
    *S.get_or_init(|| unsafe {
        let agent = wz(concat!("RustyExplorer-OneDriveSync/", env!("CARGO_PKG_VERSION")));
        let s = WinHttpOpen(agent.as_ptr(), ACCESS_AUTOMATIC_PROXY, std::ptr::null(), std::ptr::null(), 0);
        if s != 0 {
            WinHttpSetTimeouts(s, 15000, 15000, 60000, 90000);
        }
        s
    })
}

fn header(r: isize, name: &str) -> Option<String> {
    let name = wz(name);
    let mut buf = vec![0u16; 8192];
    let mut len = (buf.len() * 2) as u32;
    let ok = unsafe { WinHttpQueryHeaders(r, QUERY_CUSTOM, name.as_ptr(), buf.as_mut_ptr() as *mut c_void, &mut len, std::ptr::null_mut()) };
    (ok != 0).then(|| String::from_utf16_lossy(&buf[..len as usize / 2]))
}

/// One request over https. Every status is returned; errors are transport failures, a sink that
/// failed, or `stop` answering true.
pub fn send(method: &str, url: &str, headers: &[String], body: Option<&[u8]>, mut sink: Option<Sink>, stop: &dyn Fn() -> bool) -> Result<Reply, String> {
    let rest = url.strip_prefix("https://").ok_or(tr!("not an https URL"))?;
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().map_err(|_| tr!("bad port in a URL"))?),
        None => (hostport, 443),
    };
    unsafe {
        if session() == 0 {
            return Err(fail("WinHttpOpen"));
        }
        let c = H(WinHttpConnect(session(), wz(host).as_ptr(), port, 0));
        if c.0 == 0 {
            return Err(fail(&tf!("connecting to {0}", host)));
        }
        let r = H(WinHttpOpenRequest(c.0, wz(method).as_ptr(), wz(path).as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), FLAG_SECURE));
        if r.0 == 0 {
            return Err(fail("WinHttpOpenRequest"));
        }
        // without this the Authorization header could follow a redirect
        if WinHttpSetOption(r.0, OPTION_REDIRECT_POLICY, &REDIRECT_NEVER as *const u32 as *const c_void, 4) == 0 {
            return Err(fail("WinHttpSetOption"));
        }
        let hdr = wz(&headers.join("\r\n"));
        let (hp, hl) = if headers.is_empty() { (std::ptr::null(), 0) } else { (hdr.as_ptr(), u32::MAX) };
        let body = body.unwrap_or(&[]);
        if WinHttpSendRequest(r.0, hp, hl, std::ptr::null(), 0, body.len() as u32, 0) == 0 {
            return Err(fail(&tf!("the request to {0}", host)));
        }
        for piece in body.chunks(64 * 1024) {
            let mut at = 0;
            while at < piece.len() {
                if stop() {
                    return Err("stopped".into());
                }
                let mut n = 0u32;
                if WinHttpWriteData(r.0, piece[at..].as_ptr() as *const c_void, (piece.len() - at) as u32, &mut n) == 0 || n == 0 {
                    return Err(fail(&tf!("sending to {0}", host)));
                }
                at += n as usize;
            }
        }
        if WinHttpReceiveResponse(r.0, std::ptr::null_mut()) == 0 {
            return Err(fail(&tf!("the answer of {0}", host)));
        }
        let (mut status, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(r.0, QUERY_STATUS_NUMBER, std::ptr::null(), &mut status as *mut u32 as *mut c_void, &mut n, std::ptr::null_mut());
        let mut reply = Reply { status, retry_after: header(r.0, "Retry-After").and_then(|v| v.trim().parse().ok()), location: header(r.0, "Location"), body: vec![] };
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            if stop() {
                return Err("stopped".into());
            }
            let mut got = 0u32;
            if WinHttpReadData(r.0, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut got) == 0 {
                return Err(fail(&tf!("reading from {0}", host)));
            }
            if got == 0 {
                break;
            }
            let piece = &buf[..got as usize];
            match sink.as_mut() {
                Some(f) if reply.ok() => f(piece)?,
                _ => reply.body.extend_from_slice(piece),
            }
        }
        Ok(reply)
    }
}
