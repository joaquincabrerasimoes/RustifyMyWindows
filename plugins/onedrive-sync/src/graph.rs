//! Microsoft Graph: requests with the access token, and what their answers mean for a file.
use crate::db::Rem;
use crate::json::{self, Json};
use crate::net::{self, Reply};
use crate::{disk, lk, oauth, time, Shared};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const GRAPH: &str = "https://graph.microsoft.com/v1.0";

pub enum Fail {
    /// Only this file: noted as a problem and tried again later.
    Item(String),
    /// It changed in OneDrive meanwhile: list again.
    Stale,
    /// It is being changed on this PC right now: try again shortly.
    Soon,
    /// Nothing can go on: offline, signed out, stopped...
    Abort(String),
}
pub type Res<T> = Result<T, Fail>;

/// Sleep, unless stopped.
pub fn rest(secs: u64, stop: &dyn Fn() -> bool) -> Res<()> {
    let until = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < until {
        if stop() {
            return Err(Fail::Abort("stopped".into()));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

pub struct Client {
    sh: Arc<Shared>,
    /// One thread at a time renews the token.
    token: Mutex<()>,
    /// OneDrive asked to slow down: nobody asks for anything until then.
    quiet: Mutex<Option<Instant>>,
}

impl Client {
    pub fn new(sh: Arc<Shared>) -> Client {
        Client { sh, token: Mutex::new(()), quiet: Mutex::new(None) }
    }

    /// A request with the access token, only ever sent to Microsoft Graph. Renews the token after
    /// a 401 and waits when OneDrive asks to slow down.
    pub fn authed(&self, method: &str, url: &str, headers: &[String], body: Option<&[u8]>, stop: &dyn Fn() -> bool) -> Res<Reply> {
        if !url.starts_with("https://graph.microsoft.com/") {
            return Err(Fail::Abort(tr!("OneDrive answered with an address that isn't Microsoft Graph's").into()));
        }
        let mut renewed = false;
        let mut waits = 0;
        loop {
            let quiet = *lk(&self.quiet);
            if let Some(t) = quiet.and_then(|t| t.checked_duration_since(Instant::now())) {
                rest(t.as_secs() + 1, stop)?;
                continue;
            }
            let token = {
                let _one = lk(&self.token);
                oauth::access_token(&self.sh.host, &self.sh.provider()).map_err(Fail::Abort)?
            };
            let mut h = vec![format!("Authorization: Bearer {0}", token)];
            h.extend_from_slice(headers);
            let r = net::send(method, url, &h, body, None, stop).map_err(|e| Fail::Abort(tf!("can't reach OneDrive ({0})", e)))?;
            match r.status {
                401 if !renewed => {
                    renewed = true;
                    let _one = lk(&self.token);
                    oauth::expire();
                }
                401 => return Err(Fail::Abort(oauth::signed_out(tr!("OneDrive refused the sign-in: sign in again").into()))),
                429 | 503 | 509 if waits < 6 => {
                    waits += 1;
                    let until = Instant::now() + Duration::from_secs(r.retry_after.unwrap_or(2 << waits).min(600));
                    let mut q = lk(&self.quiet);
                    *q = Some(q.map_or(until, |t| t.max(until)));
                }
                500 | 502 | 504 if waits < 6 => {
                    waits += 1;
                    rest(r.retry_after.unwrap_or(2 << waits).min(600), stop)?;
                }
                429 | 503 | 509 => return Err(Fail::Abort(tr!("OneDrive is busy").into())),
                _ => return Ok(r),
            }
        }
    }
}

/// The JSON of a successful answer, or what its status means for the item.
pub fn answer(r: &Reply) -> Res<Json> {
    let j = json::parse(&r.text()).unwrap_or(Json::Null);
    if r.ok() {
        return Ok(j);
    }
    let e = j.at("error");
    let msg = e.str("message").unwrap_or(tr!("request refused")).trim().to_string();
    Err(match r.status {
        404 | 409 | 410 | 412 => Fail::Stale,
        423 => Fail::Item(tr!("it's locked in OneDrive (open in Office, perhaps)").into()),
        507 => Fail::Item(tr!("your OneDrive is full").into()),
        s => Fail::Item(tf!("OneDrive: {0} (HTTP {1})", msg, s)),
    })
}

/// A driveItem of Microsoft Graph.
pub fn item(j: &Json, parent: &str) -> Option<Rem> {
    let name = j.str("name")?.to_string();
    let has = |k: &str| j.get(k).is_some_and(|v| !v.is_null());
    let dir = has("folder");
    let etag = j.str("eTag").unwrap_or("").to_string();
    let ctag = j.str("cTag").filter(|c| !c.is_empty()).map_or_else(|| etag.clone(), str::to_string);
    Some(Rem {
        parent: j.at("parentReference").str("id").unwrap_or(parent).to_string(),
        held: has("package") || has("remoteItem") || has("malware") || !(dir || has("file")) || !disk::valid_name(&name),
        name,
        dir,
        size: j.num("size").unwrap_or(0.0) as u64,
        etag,
        // of a folder it changes with everything in it: not kept
        ctag: if dir { String::new() } else { ctag },
        hash: j.at("file").at("hashes").str("quickXorHash").unwrap_or("").to_string(),
        mtime: j.at("fileSystemInfo").str("lastModifiedDateTime").and_then(time::parse_rfc3339).unwrap_or(0),
    })
}
