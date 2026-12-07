//! Google Calendar for Rusty Explorer (an exe plugin).
//!
//! * `calendar.calendars`: the user's calendar list (read-only when Google only lets them read).
//! * `calendar.events`: a full listing of Rusty Explorer's window, then Google's sync tokens for
//!   the changes; a new full listing twice a day, so the window moves along with the date.
//! * `calendar.create` / `update` / `delete`: the events changed in the clock flyout.
//!
//! Sign-in: OAuth with PKCE in the browser (plugins/sdk/oauth.rs). The client ID comes from the
//! settings, or from `CLIENT_ID` below when Rustify My Windows ships one.
#![windows_subsystem = "windows"]

#[path = "../../../shared/http.rs"]
mod http;
#[path = "../../../shared/json.rs"]
#[allow(dead_code)]
mod json;
#[path = "../../sdk/oauth.rs"]
mod oauth;
#[macro_use]
#[allow(unused_macros)]
#[path = "../../sdk/rpc.rs"]
mod rpc;
#[path = "../../sdk/time.rs"]
mod time;

use json::Json;
use oauth::Provider;
use rpc::{Host, Plugin};
use std::sync::Arc;

/// The official Desktop app client of Rustify My Windows (empty until it's registered: then
/// users must set their own in the settings).
const CLIENT_ID: &str = "";
const CLIENT_SECRET: &str = "";

const API: &str = "https://www.googleapis.com/calendar/v3";
/// A full listing again after this long, so the window Rusty Explorer asks for stays covered.
const FULL_EVERY: i64 = 12 * 3600;

fn provider(host: &Host) -> Provider {
    let (id, secret) = (host.setting("client_id"), host.setting("client_secret"));
    let own = !id.trim().is_empty();
    Provider {
        name: "Google",
        auth_url: "https://accounts.google.com/o/oauth2/v2/auth",
        token_url: "https://oauth2.googleapis.com/token",
        scopes: "https://www.googleapis.com/auth/calendar openid email",
        redirect_host: "127.0.0.1",
        extra: "access_type=offline&prompt=consent",
        client_id: if own { id.trim().to_string() } else { CLIENT_ID.to_string() },
        client_secret: if own { secret.trim().to_string() } else { CLIENT_SECRET.to_string() },
    }
}

fn enc(s: &str) -> String {
    http::form_encode(s)
}

/// GET/POST/... that must succeed (2xx).
fn api(host: &Host, method: &str, url: &str, body: Option<&Json>) -> Result<Json, String> {
    let p = provider(host);
    let (status, j) = oauth::call(host, &p, method, url, &[], body)?;
    if (200..300).contains(&status) {
        Ok(j)
    } else {
        Err(oauth::api_error(&p, status, &j))
    }
}

// ------------------------------------------------------------------ events

/// `{date}` or `{dateTime}` of Google -> the plugin API's form, and whether it's all-day.
fn when(j: &Json) -> Option<(String, bool)> {
    if let Some(d) = j.str("date") {
        return Some((d.get(..10)?.to_string(), true));
    }
    Some((time::fmt_utc(time::parse_rfc3339(j.str("dateTime")?)?), false))
}

/// A Google event -> the plugin API's event (docs/plugins.md, "Events").
fn from_google(e: &Json) -> Option<Json> {
    let id = e.str("id")?;
    if e.str("status") == Some("cancelled") {
        return Some(Json::obj(vec![("id", id.into()), ("deleted", true.into())]));
    }
    let (start, all_day) = when(e.at("start"))?;
    let end = when(e.at("end")).map(|w| w.0).unwrap_or_else(|| start.clone());
    let updated = e.str("updated").and_then(time::parse_rfc3339).map(time::fmt_utc).unwrap_or_default();
    Some(Json::obj(vec![
        ("id", id.into()),
        ("title", e.str("summary").unwrap_or("(No title)").into()),
        ("start", start.into()),
        ("end", end.into()),
        ("all_day", all_day.into()),
        ("location", e.str("location").unwrap_or("").into()),
        ("notes", e.str("description").unwrap_or("").into()),
        ("etag", e.str("etag").unwrap_or("").into()),
        ("updated", updated.into()),
    ]))
}

/// The plugin API's event -> the fields Google takes (create and PATCH).
fn to_google(ev: &Json) -> Json {
    let all_day = ev.bool("all_day");
    let w = |s: &str| {
        if all_day {
            Json::obj(vec![("date", s.get(..10).unwrap_or(s).into()), ("dateTime", Json::Null), ("timeZone", Json::Null)])
        } else {
            Json::obj(vec![("dateTime", s.into()), ("date", Json::Null), ("timeZone", "UTC".into())])
        }
    };
    Json::obj(vec![
        ("summary", ev.str("title").unwrap_or("").into()),
        ("location", ev.str("location").unwrap_or("").into()),
        ("description", ev.str("notes").unwrap_or("").into()),
        ("start", w(ev.str("start").unwrap_or(""))),
        ("end", w(ev.str("end").or(ev.str("start")).unwrap_or(""))),
    ])
}

/// Our sync token: `<time of the full listing>|<Google's nextSyncToken>`.
fn split_token(t: &str) -> Option<(i64, &str)> {
    let (at, tok) = t.split_once('|')?;
    Some((at.parse().ok()?, tok)).filter(|x| !x.1.is_empty())
}

fn events(host: &Host, p: &Json) -> Result<Json, String> {
    let cal = p.str("calendar").ok_or("no calendar")?;
    let (from, to) = (p.str("from").unwrap_or(""), p.str("to").unwrap_or(""));
    let base = format!("{API}/calendars/{}/events?singleEvents=true&maxResults=2500", enc(cal));
    let fresh = split_token(p.str("sync_token").unwrap_or("")).filter(|(at, _)| time::now() - at < FULL_EVERY);
    // incremental first; Google answers 410 when the token is too old: then a full listing
    if let Some((at, tok)) = fresh {
        match list(host, &format!("{base}&syncToken={}", enc(tok))) {
            Ok((evs, next)) => {
                return Ok(Json::obj(vec![("events", Json::Arr(evs)), ("sync_token", format!("{at}|{next}").into()), ("full", false.into())]));
            }
            Err(e) if e.contains("HTTP 410") => {}
            Err(e) => return Err(e),
        }
    }
    let started = time::now();
    let (evs, next) = list(host, &format!("{base}&timeMin={}&timeMax={}", enc(from), enc(to)))?;
    let evs: Vec<Json> = evs.into_iter().filter(|e| !e.bool("deleted")).collect();
    Ok(Json::obj(vec![("events", Json::Arr(evs)), ("sync_token", format!("{started}|{next}").into()), ("full", true.into())]))
}

/// Every page of a listing: the events and the nextSyncToken of the last page.
fn list(host: &Host, url: &str) -> Result<(Vec<Json>, String), String> {
    let mut out = vec![];
    let mut page = String::new();
    for _ in 0..200 {
        let u = if page.is_empty() { url.to_string() } else { format!("{url}&pageToken={}", enc(&page)) };
        let j = api(host, "GET", &u, None)?;
        out.extend(j.at("items").arr().iter().filter_map(from_google));
        match j.str("nextPageToken") {
            Some(t) if !t.is_empty() => page = t.to_string(),
            _ => return Ok((out, j.str("nextSyncToken").unwrap_or("").to_string())),
        }
    }
    Err("Google: too many pages".into())
}

fn calendars(host: &Host) -> Result<Json, String> {
    if !oauth::signed_in(host) {
        // signed out: no calendars (Rusty Explorer forgets the ones it had)
        return Ok(Json::obj(vec![("calendars", Json::Arr(vec![]))]));
    }
    let mut out = vec![];
    let mut page = String::new();
    loop {
        let mut u = format!("{API}/users/me/calendarList?minAccessRole=reader&maxResults=250");
        if !page.is_empty() {
            u += &format!("&pageToken={}", enc(&page));
        }
        let j = api(host, "GET", &u, None)?;
        for c in j.at("items").arr() {
            let Some(id) = c.str("id") else { continue };
            if c.bool("deleted") || c.bool("hidden") {
                continue;
            }
            let role = c.str("accessRole").unwrap_or("reader");
            out.push(Json::obj(vec![
                ("id", id.into()),
                ("name", c.str("summaryOverride").or(c.str("summary")).unwrap_or(id).into()),
                ("color", c.str("backgroundColor").unwrap_or("").into()),
                ("readonly", matches!(role, "reader" | "freeBusyReader").into()),
            ]));
        }
        match j.str("nextPageToken") {
            Some(t) if !t.is_empty() => page = t.to_string(),
            _ => break,
        }
    }
    Ok(Json::obj(vec![("calendars", Json::Arr(out))]))
}

fn write_event(host: &Host, method: &str, p: &Json) -> Result<Json, String> {
    let cal = p.str("calendar").ok_or("no calendar")?;
    let ev = p.at("event");
    let body = to_google(ev);
    let url = match method {
        "calendar.create" => format!("{API}/calendars/{}/events", enc(cal)),
        _ => format!("{API}/calendars/{}/events/{}", enc(cal), enc(ev.str("id").ok_or("no event id")?)),
    };
    let j = api(host, if method == "calendar.create" { "POST" } else { "PATCH" }, &url, Some(&body))?;
    Ok(Json::obj(vec![("event", from_google(&j).ok_or("Google answered without the event")?)]))
}

fn delete_event(host: &Host, p: &Json) -> Result<Json, String> {
    let cal = p.str("calendar").ok_or("no calendar")?;
    let id = p.str("id").ok_or("no event id")?;
    let pr = provider(host);
    let (status, j) = oauth::call(host, &pr, "DELETE", &format!("{API}/calendars/{}/events/{}", enc(cal), enc(id)), &[], None)?;
    // already gone is fine
    if (200..300).contains(&status) || status == 404 || status == 410 {
        Ok(Json::Obj(vec![]))
    } else {
        Err(oauth::api_error(&pr, status, &j))
    }
}

// ------------------------------------------------------------------ account

fn sign_in(host: &Host) -> Result<String, String> {
    let p = provider(host);
    if p.client_id.is_empty() {
        return Err("This build has no Google client ID yet: set your own OAuth client ID and secret in this plugin's Settings (docs/plugins.md explains how).".into());
    }
    oauth::sign_in(host, &p)?;
    let who = api(host, "GET", "https://openidconnect.googleapis.com/v1/userinfo", None)
        .ok()
        .and_then(|j| j.str("email").map(str::to_string))
        .unwrap_or_default();
    host.set_setting("account", &who);
    show_status(host, &who);
    host.refresh(&["calendar"]);
    Ok(if who.is_empty() { "Signed in to Google.".into() } else { format!("Signed in as {who}.") })
}

fn show_status(host: &Host, account: &str) {
    host.status(&match account {
        "" => "Not signed in. Use Sign in to Google in this plugin's settings.".to_string(),
        a => format!("Signed in as {a}"),
    });
}

struct Plug;

impl Plugin for Plug {
    fn initialize(&self, host: &Arc<Host>, p: &Json) -> Result<Json, String> {
        show_status(host, p.at("settings").str("account").unwrap_or(""));
        Ok(Json::obj(vec![("capabilities", Json::obj(vec![("calendar", true.into())]))]))
    }

    fn request(&self, host: &Arc<Host>, method: &str, p: &Json) -> Result<Json, String> {
        match method {
            "calendar.calendars" => calendars(host),
            "calendar.events" => events(host, p),
            "calendar.create" | "calendar.update" => write_event(host, method, p),
            "calendar.delete" => delete_event(host, p),
            "action" => {
                let msg = match p.str("key").unwrap_or("") {
                    "sign_in" => sign_in(host)?,
                    "sign_out" => {
                        oauth::sign_out(host);
                        host.set_setting("account", "");
                        show_status(host, "");
                        host.refresh(&["calendar"]);
                        "Signed out of Google.".into()
                    }
                    k => return Err(format!("Google Calendar has no action {k}")),
                };
                Ok(Json::obj(vec![("message", msg.into())]))
            }
            _ => Err(format!("Google Calendar doesn't know {method}")),
        }
    }
}

fn main() {
    http::set_agent(&format!("RustyExplorer-GoogleCalendar/{}", env!("CARGO_PKG_VERSION")));
    rpc::run_exe(Plug);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_events() {
        let timed = json::parse(r#"{"id":"a1","status":"confirmed","summary":"Lunch","start":{"dateTime":"2026-12-07T12:30:00-03:00"},"end":{"dateTime":"2026-12-07T13:30:00-03:00"},"updated":"2026-12-01T10:00:00.123Z","etag":"\"3\""}"#).unwrap();
        let e = from_google(&timed).unwrap();
        assert_eq!(e.str("start"), Some("2026-12-07T15:30:00Z"));
        assert_eq!(e.str("end"), Some("2026-12-07T16:30:00Z"));
        assert_eq!(e.str("updated"), Some("2026-12-01T10:00:00Z"));
        assert!(!e.bool("all_day"));
        let day = json::parse(r#"{"id":"b","start":{"date":"2026-12-24"},"end":{"date":"2026-12-26"}}"#).unwrap();
        let e = from_google(&day).unwrap();
        assert!(e.bool("all_day"));
        assert_eq!(e.str("end"), Some("2026-12-26"));
        let gone = from_google(&json::parse(r#"{"id":"c","status":"cancelled"}"#).unwrap()).unwrap();
        assert!(gone.bool("deleted"));
        // and back
        let g = to_google(&e);
        assert_eq!(g.at("start").str("date"), Some("2026-12-24"));
        assert!(g.at("start").at("dateTime").is_null());
    }

    #[test]
    fn sync_tokens() {
        assert_eq!(split_token("1700000000|abc"), Some((1700000000, "abc")));
        assert_eq!(split_token("1700000000|"), None);
        assert_eq!(split_token(""), None);
    }
}
