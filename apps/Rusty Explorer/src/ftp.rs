//! Minimal, dependency free FTP client (RFC 959 + EPSV/MLSD/REST/UTF8) with a
//! per server connection pool so transfers can run on many connections at once.
use crate::config::{self, FtpServerCfg};
use crate::sys::*;
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct FtpEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: u64,
}

pub struct FtpConn {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
    peer: IpAddr,
    mlsd: bool,
    utf8: bool,
}

fn err(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::Other, msg.into())
}

impl FtpConn {
    pub fn connect(host: &str, port: u16, user: &str, pass: &str) -> io::Result<FtpConn> {
        let addr = (host, port).to_socket_addrs()?.next().ok_or_else(|| err(tf!("Cannot resolve {0}", host)))?;
        let s = TcpStream::connect_timeout(&addr, Duration::from_secs(10))?;
        s.set_read_timeout(Some(Duration::from_secs(60)))?;
        s.set_write_timeout(Some(Duration::from_secs(60)))?;
        let _ = s.set_nodelay(true);
        let peer = s.peer_addr()?.ip();
        let mut c = FtpConn { reader: BufReader::new(s.try_clone()?), writer: s, peer, mlsd: false, utf8: false };
        let (code, msg) = c.read_reply()?;
        if code != 220 {
            return Err(err(tf!("Server refused connection: {0} {1}", code, msg)));
        }
        let user = if user.is_empty() { "anonymous" } else { user };
        let pass = if user == "anonymous" && pass.is_empty() { "anonymous@" } else { pass };
        let (code, msg) = c.cmd(&format!("USER {user}"))?;
        if code == 331 || code == 332 {
            let (code, msg) = c.cmd(&format!("PASS {pass}"))?;
            if code != 230 && code != 202 {
                return Err(err(tf!("Login failed: {0} {1}", code, msg)));
            }
        } else if code != 230 {
            return Err(err(tf!("Login failed: {0} {1}", code, msg)));
        }
        if let Ok((211, feat)) = c.cmd("FEAT") {
            let f = feat.to_ascii_uppercase();
            c.mlsd = f.contains("MLSD") || f.contains("MLST");
            c.utf8 = f.contains("UTF8");
        }
        if c.utf8 {
            let _ = c.cmd("OPTS UTF8 ON");
        }
        let (code, msg) = c.cmd("TYPE I")?;
        if code != 200 {
            return Err(err(tf!("TYPE I failed: {0} {1}", code, msg)));
        }
        Ok(c)
    }

    fn send(&mut self, line: &str) -> io::Result<()> {
        self.writer.write_all(line.as_bytes())?;
        self.writer.write_all(b"\r\n")
    }
    fn read_line(&mut self) -> io::Result<String> {
        let mut buf = Vec::new();
        let n = self.reader.read_until(b'\n', &mut buf)?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::ConnectionAborted, tr!("Connection closed by server")));
        }
        Ok(String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string())
    }
    fn read_reply(&mut self) -> io::Result<(u32, String)> {
        let first = self.read_line()?;
        if first.len() < 3 {
            return Err(err(tf!("Bad reply: {0}", first)));
        }
        let code: u32 = first[..3].parse().map_err(|_| err(tf!("Bad reply: {0}", first)))?;
        let mut text = first.get(4..).unwrap_or("").to_string();
        if first.as_bytes().get(3) == Some(&b'-') {
            let end = format!("{code} ");
            loop {
                let l = self.read_line()?;
                if l.starts_with(&end) || l == code.to_string() {
                    break;
                }
                text.push('\n');
                text.push_str(&l);
            }
        }
        Ok((code, text))
    }
    pub fn cmd(&mut self, line: &str) -> io::Result<(u32, String)> {
        self.send(line)?;
        self.read_reply()
    }
    fn expect(&mut self, line: &str, ok: &[u32]) -> io::Result<String> {
        let (code, msg) = self.cmd(line)?;
        if ok.contains(&code) {
            Ok(msg)
        } else {
            Err(err(format!("{code} {msg}")))
        }
    }
    fn data_conn(&mut self) -> io::Result<TcpStream> {
        let (code, msg) = self.cmd("EPSV")?;
        let port: u16 = if code == 229 {
            let a = msg.find("(|||").ok_or_else(|| err(tr!("Bad EPSV reply")))?;
            let rest = &msg[a + 4..];
            let b = rest.find('|').ok_or_else(|| err(tr!("Bad EPSV reply")))?;
            rest[..b].parse().map_err(|_| err(tr!("Bad EPSV port")))?
        } else {
            let (code, msg) = self.cmd("PASV")?;
            if code != 227 {
                return Err(err(tf!("Passive mode failed: {0} {1}", code, msg)));
            }
            let a = msg.find('(').map(|i| i + 1).unwrap_or(0);
            let nums: Vec<u16> = msg[a..]
                .split(|c: char| !c.is_ascii_digit())
                .filter(|s| !s.is_empty())
                .take(6)
                .filter_map(|s| s.parse().ok())
                .collect();
            if nums.len() < 6 {
                return Err(err(tr!("Bad PASV reply")));
            }
            // Use the control connection's address: robust behind NAT.
            nums[4] * 256 + nums[5]
        };
        let s = TcpStream::connect_timeout(&SocketAddr::new(self.peer, port), Duration::from_secs(10))?;
        s.set_read_timeout(Some(Duration::from_secs(120)))?;
        s.set_write_timeout(Some(Duration::from_secs(120)))?;
        Ok(s)
    }

    pub fn list(&mut self, path: &str) -> io::Result<Vec<FtpEntry>> {
        let mut data = self.data_conn()?;
        let use_mlsd = self.mlsd;
        let cmd = if use_mlsd { format!("MLSD {path}") } else { format!("LIST {path}") };
        let (code, msg) = self.cmd(&cmd)?;
        if code != 150 && code != 125 {
            drop(data);
            if use_mlsd && (code == 500 || code == 501 || code == 502) {
                self.mlsd = false;
                return self.list(path);
            }
            return Err(err(format!("{code} {msg}")));
        }
        let mut buf = Vec::new();
        data.read_to_end(&mut buf)?;
        drop(data);
        let (code, msg) = self.read_reply()?;
        if code != 226 && code != 250 {
            return Err(err(format!("{code} {msg}")));
        }
        let text = String::from_utf8_lossy(&buf);
        let mut out = Vec::new();
        for line in text.lines() {
            let e = if use_mlsd { parse_mlsd(line) } else { parse_list(line) };
            if let Some(e) = e {
                if e.name != "." && e.name != ".." {
                    out.push(e);
                }
            }
        }
        Ok(out)
    }

    /// Download `path` starting at `offset`. `sink` returns false to cancel.
    pub fn retr(&mut self, path: &str, offset: u64, sink: &mut dyn FnMut(&[u8]) -> io::Result<bool>) -> io::Result<()> {
        let mut data = self.data_conn()?;
        if offset > 0 {
            self.expect(&format!("REST {offset}"), &[350])?;
        }
        let (code, msg) = self.cmd(&format!("RETR {path}"))?;
        if code != 150 && code != 125 {
            return Err(err(format!("{code} {msg}")));
        }
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let n = data.read(&mut buf)?;
            if n == 0 {
                break;
            }
            if !sink(&buf[..n])? {
                drop(data);
                let _ = self.send("ABOR");
                let _ = self.read_reply();
                let _ = self.read_reply();
                return Err(io::Error::new(io::ErrorKind::Interrupted, tr!("Cancelled")));
            }
        }
        drop(data);
        let (code, msg) = self.read_reply()?;
        if code != 226 && code != 250 {
            return Err(err(format!("{code} {msg}")));
        }
        Ok(())
    }

    /// Upload to `path`. `source` fills the buffer and returns the byte count (0 = done).
    pub fn stor(&mut self, path: &str, source: &mut dyn FnMut(&mut [u8]) -> io::Result<usize>) -> io::Result<()> {
        let mut data = self.data_conn()?;
        let (code, msg) = self.cmd(&format!("STOR {path}"))?;
        if code != 150 && code != 125 {
            return Err(err(format!("{code} {msg}")));
        }
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let n = match source(&mut buf) {
                Ok(n) => n,
                Err(e) => {
                    drop(data);
                    let _ = self.read_reply();
                    return Err(e);
                }
            };
            if n == 0 {
                break;
            }
            data.write_all(&buf[..n])?;
        }
        let _ = data.shutdown(std::net::Shutdown::Write);
        drop(data);
        let (code, msg) = self.read_reply()?;
        if code != 226 && code != 250 {
            return Err(err(format!("{code} {msg}")));
        }
        Ok(())
    }
    pub fn mkdir(&mut self, path: &str) -> io::Result<()> {
        self.expect(&format!("MKD {path}"), &[257, 250]).map(|_| ())
    }
    pub fn rmdir(&mut self, path: &str) -> io::Result<()> {
        self.expect(&format!("RMD {path}"), &[250, 200]).map(|_| ())
    }
    pub fn delete(&mut self, path: &str) -> io::Result<()> {
        self.expect(&format!("DELE {path}"), &[250, 200]).map(|_| ())
    }
    pub fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        self.expect(&format!("RNFR {from}"), &[350])?;
        self.expect(&format!("RNTO {to}"), &[250, 200]).map(|_| ())
    }
    pub fn noop(&mut self) -> io::Result<()> {
        self.expect("NOOP", &[200]).map(|_| ())
    }
}

impl Drop for FtpConn {
    fn drop(&mut self) {
        let _ = self.writer.write_all(b"QUIT\r\n");
    }
}

// ------------------------------------------------------------------ parsing
fn ymdhms_to_ft(y: u16, mo: u16, d: u16, h: u16, mi: u16, s: u16) -> u64 {
    let st = SYSTEMTIME { wYear: y, wMonth: mo, wDayOfWeek: 0, wDay: d, wHour: h, wMinute: mi, wSecond: s, wMilliseconds: 0 };
    let mut ft = FILETIME::default();
    unsafe {
        if SystemTimeToFileTime(&st, &mut ft) != 0 {
            return ft.to_u64();
        }
    }
    0
}
fn parse_mlsd(line: &str) -> Option<FtpEntry> {
    let sp = line.find(' ')?;
    let (facts, name) = (&line[..sp], &line[sp + 1..]);
    let mut e = FtpEntry { name: name.to_string(), is_dir: false, size: 0, mtime: 0 };
    for f in facts.split(';') {
        let mut kv = f.splitn(2, '=');
        let k = kv.next()?.to_ascii_lowercase();
        let v = kv.next().unwrap_or("");
        match k.as_str() {
            "type" => {
                let t = v.to_ascii_lowercase();
                if t == "cdir" || t == "pdir" {
                    return None;
                }
                e.is_dir = t == "dir" || t.starts_with("os.unix=slink");
            }
            "size" | "sizd" => e.size = v.parse().unwrap_or(0),
            "modify" if v.len() >= 14 => {
                let n = |a: usize, b: usize| v[a..b].parse::<u16>().unwrap_or(0);
                e.mtime = ymdhms_to_ft(n(0, 4), n(4, 6), n(6, 8), n(8, 10), n(10, 12), n(12, 14));
            }
            _ => {}
        }
    }
    Some(e)
}
fn month(s: &str) -> Option<u16> {
    let m = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    m.iter().position(|x| s.eq_ignore_ascii_case(x)).map(|i| i as u16 + 1)
}
fn parse_list(line: &str) -> Option<FtpEntry> {
    let line = line.trim_end();
    if line.is_empty() || line.starts_with("total ") {
        return None;
    }
    let first = line.chars().next()?;
    if "-dlbcps".contains(first) && line.len() > 10 {
        // Unix format: perms links owner group size month day time|year name
        let mut fields = Vec::new();
        let mut rest = line;
        for _ in 0..8 {
            rest = rest.trim_start();
            let end = rest.find(char::is_whitespace)?;
            fields.push(&rest[..end]);
            rest = &rest[end..];
        }
        let mut name = rest.trim_start().to_string();
        if first == 'l' {
            if let Some(i) = name.find(" -> ") {
                name.truncate(i);
            }
        }
        let size = fields[4].parse().unwrap_or(0);
        let mo = month(fields[5]).unwrap_or(1);
        let day: u16 = fields[6].parse().unwrap_or(1);
        let (y, h, mi) = if fields[7].contains(':') {
            let mut st = SYSTEMTIME::default();
            unsafe { GetLocalTime(&mut st) };
            let mut t = fields[7].split(':');
            let h = t.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let m = t.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let y = if mo > st.wMonth { st.wYear - 1 } else { st.wYear };
            (y, h, m)
        } else {
            (fields[7].parse().unwrap_or(1970), 0, 0)
        };
        return Some(FtpEntry { name, is_dir: first == 'd' || first == 'l', size, mtime: ymdhms_to_ft(y, mo, day, h, mi, 0) });
    }
    // DOS / IIS format: MM-DD-YY  HH:MMAM  <DIR>|size  name
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() >= 4 && parts[0].contains('-') {
        let d: Vec<u16> = parts[0].split('-').filter_map(|x| x.parse().ok()).collect();
        let is_dir = parts[2].eq_ignore_ascii_case("<DIR>");
        let size = if is_dir { 0 } else { parts[2].parse().unwrap_or(0) };
        let idx = line.find(parts[2]).map(|i| i + parts[2].len()).unwrap_or(0);
        let name = line[idx..].trim().to_string();
        let t = parts[1].to_ascii_uppercase();
        let pm = t.ends_with("PM");
        let hm: Vec<u16> = t.trim_end_matches(['A', 'P', 'M']).split(':').filter_map(|x| x.parse().ok()).collect();
        let mut h = *hm.first().unwrap_or(&0);
        if pm && h < 12 {
            h += 12;
        }
        if !pm && h == 12 && t.ends_with("AM") {
            h = 0;
        }
        let (mo, dd, mut y) = (*d.first().unwrap_or(&1), *d.get(1).unwrap_or(&1), *d.get(2).unwrap_or(&70));
        if y < 100 {
            y += if y < 70 { 2000 } else { 1900 };
        }
        return Some(FtpEntry { name, is_dir, size, mtime: ymdhms_to_ft(y, mo, dd, h, *hm.get(1).unwrap_or(&0), 0) });
    }
    None
}

// ------------------------------------------------------------------ paths
pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}
pub fn parent(path: &str) -> Option<String> {
    let t = path.trim_end_matches('/');
    if t.is_empty() {
        return None;
    }
    match t.rfind('/') {
        Some(0) => Some("/".into()),
        Some(i) => Some(t[..i].to_string()),
        None => Some("/".into()),
    }
}
pub fn name_of(path: &str) -> String {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string()
}

// ------------------------------------------------------------------ servers & pool
static TRANSIENT: Mutex<Vec<FtpServerCfg>> = Mutex::new(Vec::new());
static POOL: Mutex<Option<HashMap<String, Vec<(FtpConn, Instant)>>>> = Mutex::new(None);

pub fn server(id: &str) -> Option<FtpServerCfg> {
    if let Some(s) = config::get().ftp.iter().find(|s| s.id == id || s.name.eq_ignore_ascii_case(id)) {
        return Some(s.clone());
    }
    TRANSIENT.lock().unwrap().iter().find(|s| s.id == id).cloned()
}
/// Register an ad-hoc server from a typed URL (ftp://user:pass@host:port/path).
/// Returns (server id, path).
pub fn from_url(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("ftp://").or_else(|| url.strip_prefix("FTP://"))?;
    let (auth_host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], rest[i..].to_string()),
        None => (rest, "/".to_string()),
    };
    // A saved server referenced by id or name?
    if !auth_host.contains('@') {
        if let Some(s) = server(auth_host) {
            return Some((s.id, path));
        }
    }
    let (auth, hostport) = match auth_host.rfind('@') {
        Some(i) => (&auth_host[..i], &auth_host[i + 1..]),
        None => ("", auth_host),
    };
    let (user, pass) = match auth.find(':') {
        Some(i) => (&auth[..i], &auth[i + 1..]),
        None => (auth, ""),
    };
    let (host, port) = match hostport.rfind(':') {
        Some(i) => (&hostport[..i], hostport[i + 1..].parse().unwrap_or(21)),
        None => (hostport, 21),
    };
    if host.is_empty() {
        return None;
    }
    let id = format!("{}@{}:{}", if user.is_empty() { "anonymous" } else { user }, host, port);
    let mut t = TRANSIENT.lock().unwrap();
    if !t.iter().any(|s| s.id == id) {
        t.push(FtpServerCfg { id: id.clone(), name: host.to_string(), host: host.into(), port, user: user.into(), pass: pass.into(), path: "/".into() });
    }
    Some((id, path))
}

pub fn connect(id: &str) -> io::Result<FtpConn> {
    let s = server(id).ok_or_else(|| err(tf!("Unknown FTP server '{0}'", id)))?;
    FtpConn::connect(&s.host, s.port, &s.user, &s.pass)
}
fn take_pooled(id: &str) -> Option<FtpConn> {
    let mut g = POOL.lock().unwrap();
    let v = g.get_or_insert_with(HashMap::new).get_mut(id)?;
    while let Some((mut c, t)) = v.pop() {
        if t.elapsed() < Duration::from_secs(20) || c.noop().is_ok() {
            return Some(c);
        }
    }
    None
}
pub fn give_back(id: &str, c: FtpConn) {
    let mut g = POOL.lock().unwrap();
    let v = g.get_or_insert_with(HashMap::new).entry(id.to_string()).or_default();
    if v.len() < 8 {
        v.push((c, Instant::now()));
    }
}
/// Run `f` on a pooled connection, reconnecting once if the connection died.
pub fn with_conn<R>(id: &str, mut f: impl FnMut(&mut FtpConn) -> io::Result<R>) -> Result<R, String> {
    for attempt in 0..2 {
        let mut c = match if attempt == 0 { take_pooled(id) } else { None } {
            Some(c) => c,
            None => connect(id).map_err(|e| e.to_string())?,
        };
        match f(&mut c) {
            Ok(r) => {
                give_back(id, c);
                return Ok(r);
            }
            Err(e) => {
                let retry = matches!(
                    e.kind(),
                    io::ErrorKind::ConnectionAborted | io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe | io::ErrorKind::TimedOut
                );
                if !retry || attempt == 1 {
                    return Err(e.to_string());
                }
            }
        }
    }
    Err(tr!("FTP connection failed").into())
}
