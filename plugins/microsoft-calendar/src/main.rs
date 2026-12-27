//! Microsoft Calendar for Rusty Explorer (an exe plugin), through Microsoft Graph: personal
//! (Outlook.com) and work or school (Microsoft 365) accounts.
//!
//! * `calendar.calendars`: `/me/calendars` (read-only when `canEdit` is false).
//! * `calendar.events`: `calendarView/delta` over Rusty Explorer's window, then the deltaLink for
//!   the changes; a new full listing twice a day, so the window moves along with the date.
//! * `calendar.create` / `update` / `delete`: the events changed in Rusty Explorer.
//! * `calendar.details` / `attachment` / `attach` / `detach`: the formatted body, the files, the guests
//!   and the meeting of one event, asked when its window opens. Outlook's categories are the tags.
//!
//! Sign-in: OAuth with PKCE in the browser (plugins/sdk/oauth.rs), a public client (no secret).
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

/// The official app registration of Rustify My Windows (empty until it's registered: then users
/// must set their own in the settings).
const CLIENT_ID: &str = match option_env!("RMW_MICROSOFT_SECRET_ID") {
    Some(id) => id,
    None => "",
};

const GRAPH: &str = "https://graph.microsoft.com/v1.0";
/// Times in UTC, pages of 200.
const PREFER: &str = "Prefer: odata.maxpagesize=200, outlook.timezone=\"UTC\"";
const FULL_EVERY: i64 = 12 * 3600;

fn provider(host: &Host) -> Provider {
    let id = host.setting("client_id");
    Provider {
        name: "Microsoft",
        auth_url: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
        token_url: "https://login.microsoftonline.com/common/oauth2/v2.0/token",
        scopes: "offline_access User.Read Calendars.ReadWrite MailboxSettings.Read",
        redirect_host: "localhost",
        extra: "prompt=select_account",
        client_id: if id.trim().is_empty() { CLIENT_ID.to_string() } else { id.trim().to_string() },
        client_secret: String::new(),
    }
}

fn enc(s: &str) -> String {
    http::form_encode(s)
}

/// A Graph call that must succeed (2xx).
fn api(host: &Host, method: &str, url: &str, body: Option<&Json>) -> Result<Json, String> {
    let p = provider(host);
    let (status, j) = oauth::call(host, &p, method, url, &[PREFER.to_string()], body)?;
    if (200..300).contains(&status) {
        Ok(j)
    } else {
        Err(oauth::api_error(&p, status, &j))
    }
}

// ------------------------------------------------------------------ events

/// `{dateTime, timeZone: "UTC"}` -> the plugin API's form.
fn when(j: &Json, all_day: bool) -> Option<String> {
    let dt = j.str("dateTime")?;
    if all_day {
        // the date; a repeating one can come a few hours off midnight, so the nearest
        return Some(time::fmt_date(time::parse_rfc3339(dt)? + 12 * 3600));
    }
    Some(time::fmt_utc(time::parse_rfc3339(dt)?))
}

/// A Graph event (or `@removed` entry) -> the plugin API's event.
fn from_graph(e: &Json) -> Option<Json> {
    let id = e.str("id")?;
    if e.get("@removed").is_some() {
        return Some(Json::obj(vec![("id", id.into()), ("deleted", true.into())]));
    }
    let all_day = e.bool("isAllDay");
    let start = when(e.at("start"), all_day)?;
    let end = when(e.at("end"), all_day).unwrap_or_else(|| start.clone());
    let updated = e.str("lastModifiedDateTime").and_then(time::parse_rfc3339).map(time::fmt_utc).unwrap_or_default();
    Some(Json::obj(vec![
        ("id", id.into()),
        ("title", e.str("subject").unwrap_or("").into()),
        ("start", start.into()),
        ("end", end.into()),
        ("all_day", all_day.into()),
        ("location", e.at("location").str("displayName").unwrap_or("").into()),
        ("notes", e.str("bodyPreview").unwrap_or("").into()),
        ("etag", e.str("@odata.etag").unwrap_or("").into()),
        ("updated", updated.into()),
        ("tags", Json::Arr(e.at("categories").arr().to_vec())),
        ("attachments", e.bool("hasAttachments").into()),
    ]))
}

/// The colors of Outlook's categories, `preset0` to `preset24` (Graph only documents their names).
const PRESETS: [&str; 25] = [
    "#E7484F", "#F7894A", "#B0733C", "#E8C300", "#4FA64F", "#2BA3A0", "#8A9A3A", "#3B7FD9", "#8B5FC7", "#C0417A", "#7A8FA6", "#4C5B6B", "#8A8886", "#5C5A58", "#3A3A3A", "#A4262C", "#CA5010", "#6E4B26", "#B38F00", "#0B6A0B", "#036C70",
    "#5B6421", "#174AA0", "#5C2E91", "#8E1B4F",
];
/// Outlook's categories. An error when the sign-in is older than the permission to read them.
fn categories(host: &Host) -> Result<Json, String> {
    let j = api(host, "GET", &format!("{GRAPH}/me/outlook/masterCategories"), None)?;
    let tag = |c: &Json| {
        let i: Option<usize> = c.str("color").and_then(|p| p.strip_prefix("preset")).and_then(|n| n.parse().ok());
        Some(Json::obj(vec![("name", c.str("displayName")?.into()), ("color", i.and_then(|i| PRESETS.get(i)).copied().unwrap_or("").into())]))
    };
    Ok(Json::Arr(j.at("value").arr().iter().filter_map(tag).collect()))
}
/// Give each event the color of its first category.
fn paint(events: &mut [Json], tags: &Json) {
    for e in events {
        let first = e.at("tags").arr().first().and_then(|t| t.as_str());
        let color = first.and_then(|f| tags.arr().iter().find(|t| t.str("name") == Some(f))).and_then(|t| t.str("color")).unwrap_or("").to_string();
        e.set("color", color.into());
    }
}
/// The categories as `calendars` last read them.
static TAGS: std::sync::Mutex<Json> = std::sync::Mutex::new(Json::Null);
fn tags() -> Json {
    TAGS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The plugin API's event -> Graph's fields. `with_body` and `with_tags`: only what the user changed, or
/// the format of the body (and whatever we can't show) would go.
fn to_graph(ev: &Json, with_body: bool, with_tags: bool) -> Json {
    let all_day = ev.bool("all_day");
    let w = |s: &str| {
        let dt = if all_day { format!("{}T00:00:00", s.get(..10).unwrap_or(s)) } else { s.trim_end_matches('Z').to_string() };
        Json::obj(vec![("dateTime", dt.into()), ("timeZone", "UTC".into())])
    };
    let mut j = Json::obj(vec![
        ("subject", ev.str("title").unwrap_or("").into()),
        ("isAllDay", all_day.into()),
        ("start", w(ev.str("start").unwrap_or(""))),
        ("end", w(ev.str("end").or(ev.str("start")).unwrap_or(""))),
        ("location", Json::obj(vec![("displayName", ev.str("location").unwrap_or("").into())])),
    ]);
    if with_body {
        let (kind, text) = match ev.str("notes_html").filter(|h| !h.is_empty()) {
            Some(h) => ("html", h),
            None => ("text", ev.str("notes").unwrap_or("")),
        };
        j.set("body", Json::obj(vec![("contentType", kind.into()), ("content", text.into())]));
    }
    if with_tags {
        j.set("categories", Json::Arr(ev.at("tags").arr().to_vec()));
    }
    j
}

/// Our sync token: `2:<time of the full listing>|<Graph's deltaLink>`.
fn split_token(t: &str) -> Option<(i64, &str)> {
    // "2:" since repeating events are read whole: older tokens start over
    let (at, link) = t.strip_prefix("2:")?.split_once('|')?;
    Some((at.parse().ok()?, link)).filter(|x| x.1.starts_with("https://"))
}

fn events(host: &Host, p: &Json) -> Result<Json, String> {
    let cal = p.str("calendar").ok_or("no calendar")?;
    let (from, to) = (p.str("from").unwrap_or(""), p.str("to").unwrap_or(""));
    let fresh = split_token(p.str("sync_token").unwrap_or("")).filter(|(at, _)| time::now() - at < FULL_EVERY);
    // the deltaLink first; Graph answers 410 when it's too old: then a full listing
    if let Some((at, link)) = fresh {
        match list(host, link) {
            Ok((mut evs, next)) => {
                paint(&mut evs, &tags());
                return Ok(Json::obj(vec![("events", Json::Arr(evs)), ("sync_token", format!("2:{at}|{next}").into()), ("full", false.into())]));
            }
            Err(e) if e.contains("HTTP 410") || e.contains("SyncStateNotFound") => {}
            Err(e) => return Err(e),
        }
    }
    let started = time::now();
    let url = format!("{GRAPH}/me/calendars/{}/calendarView/delta?startDateTime={}&endDateTime={}", enc(cal), enc(from), enc(to));
    let (evs, next) = list(host, &url)?;
    let mut evs: Vec<Json> = evs.into_iter().filter(|e| !e.bool("deleted")).collect();
    paint(&mut evs, &tags());
    Ok(Json::obj(vec![("events", Json::Arr(evs)), ("sync_token", format!("2:{started}|{next}").into()), ("full", true.into())]))
}

/// Events that repeat: the listing has the series and each of its days, and the days may have only
/// their id and times. They take the title, "all day", place and notes of the series, which is not
/// an event itself.
fn whole(host: &Host, raw: Vec<Json>) -> Result<Vec<Json>, String> {
    const FIELDS: [&str; 7] = ["subject", "isAllDay", "categories", "hasAttachments", "location", "bodyPreview", "lastModifiedDateTime"];
    let is_series = |e: &Json| e.str("type") == Some("seriesMaster");
    let mut series: std::collections::HashMap<String, Json> = raw.iter().filter(|e| is_series(e)).filter_map(|e| Some((e.str("id")?.to_string(), e.clone()))).collect();
    let mut out = Vec::with_capacity(raw.len());
    for mut e in raw {
        if is_series(&e) {
            // may have been kept as an event by an older version
            out.push(Json::obj(vec![("id", e.str("id").unwrap_or("").into()), ("deleted", true.into())]));
            continue;
        }
        let of = e.str("seriesMasterId").unwrap_or("").to_string();
        if e.get("@removed").is_none() && !of.is_empty() && FIELDS[..2].iter().any(|f| e.get(f).is_none()) {
            if !series.contains_key(&of) {
                let m = match api(host, "GET", &format!("{GRAPH}/me/events/{}?$select={}", enc(&of), FIELDS.join(",")), None) {
                    Ok(m) => m,
                    Err(x) if x.contains("HTTP 404") => Json::Obj(vec![]),
                    Err(x) => return Err(x),
                };
                series.insert(of.clone(), m);
            }
            for f in FIELDS {
                if let (None, Some(v)) = (e.get(f), series[&of].get(f)) {
                    let v = v.clone();
                    e.set(f, v);
                }
            }
        }
        out.extend(from_graph(&e));
    }
    Ok(out)
}

/// Follows nextLinks; returns the events and the final deltaLink.
fn list(host: &Host, url: &str) -> Result<(Vec<Json>, String), String> {
    let mut out = vec![];
    let mut u = url.to_string();
    for _ in 0..500 {
        let j = api(host, "GET", &u, None)?;
        out.extend(j.at("value").arr().iter().cloned());
        if let Some(next) = j.str("@odata.nextLink") {
            u = next.to_string();
            continue;
        }
        return Ok((whole(host, out)?, j.str("@odata.deltaLink").unwrap_or("").to_string()));
    }
    Err("Microsoft: too many pages".into())
}

fn calendars(host: &Host) -> Result<Json, String> {
    if !oauth::signed_in(host) {
        return Ok(Json::obj(vec![("calendars", Json::Arr(vec![]))]));
    }
    // signed in before we asked for the categories: everything else still works
    let who = host.setting("account");
    let tags = match categories(host) {
        Ok(t) => {
            show_status(host, &who);
            t
        }
        Err(e) => {
            host.log("warn", &format!("categories: {e}"));
            if e.contains("HTTP 403") {
                host.status(&format!("Signed in as {who}. Sign in again to use the colors of Outlook's categories."));
            }
            tags()
        }
    };
    *TAGS.lock().unwrap_or_else(|e| e.into_inner()) = tags.clone();
    let mut out = vec![];
    let mut u = format!("{GRAPH}/me/calendars?$top=100");
    for _ in 0..20 {
        let j = api(host, "GET", &u, None)?;
        for c in j.at("value").arr() {
            let Some(id) = c.str("id") else { continue };
            out.push(Json::obj(vec![
                ("id", id.into()),
                ("name", c.str("name").unwrap_or(id).into()),
                ("color", c.str("hexColor").unwrap_or("").into()),
                ("readonly", (!c.bool("canEdit")).into()),
                ("tags", tags.clone()),
                ("details", true.into()),
                ("attachments", "files".into()),
                ("pictures", true.into()),
            ]));
        }
        match j.str("@odata.nextLink") {
            Some(n) => u = n.to_string(),
            None => break,
        }
    }
    Ok(Json::obj(vec![("calendars", Json::Arr(out))]))
}

fn write_event(host: &Host, method: &str, p: &Json) -> Result<Json, String> {
    let cal = p.str("calendar").ok_or("no calendar")?;
    let ev = p.at("event");
    let j = if method == "calendar.create" {
        api(host, "POST", &format!("{GRAPH}/me/calendars/{}/events", enc(cal)), Some(&to_graph(ev, true, true)))?
    } else {
        let url = format!("{GRAPH}/me/events/{}", enc(ev.str("id").ok_or("no event id")?));
        let changed = |what: &str| ev.at("edited").arr().iter().any(|x| x.as_str() == Some(what));
        api(host, "PATCH", &url, Some(&to_graph(ev, changed("notes"), changed("tags"))))?
    };
    let mut e = [from_graph(&j).ok_or("Microsoft answered without the event")?];
    paint(&mut e, &tags());
    let [e] = e;
    Ok(Json::obj(vec![("event", e)]))
}

// ------------------------------------------------------------------ one event, whole

fn event_url(p: &Json) -> Result<String, String> {
    Ok(format!("{GRAPH}/me/events/{}", enc(p.str("event").ok_or("no event id")?)))
}
fn details(host: &Host, p: &Json) -> Result<Json, String> {
    let url = event_url(p)?;
    let e = api(host, "GET", &format!("{url}?$select=body,hasAttachments,attendees,organizer,isOrganizer,onlineMeeting,webLink"), None)?;
    let body = e.at("body");
    let text = body.str("content").unwrap_or("");
    let html = if body.str("contentType") == Some("text") { text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace("\r\n", "\n").replace('\n', "<br>") } else { text.to_string() };
    // pictures in the body don't count for hasAttachments
    let mut files = vec![];
    if e.bool("hasAttachments") || html.contains("cid:") {
        // without what is in them, which would be the whole of every file
        let list = format!("{url}/attachments?$select=id,name,contentType,size,isInline,microsoft.graph.fileAttachment/contentId");
        let j = api(host, "GET", &list, None).or_else(|_| api(host, "GET", &format!("{url}/attachments"), None))?;
        for a in j.at("value").arr() {
            files.push(Json::obj(vec![
                ("id", a.str("id").unwrap_or("").into()),
                ("name", a.str("name").unwrap_or("attachment").into()),
                ("size", a.num("size").unwrap_or(0.0).into()),
                ("inline", a.bool("isInline").into()),
                ("cid", a.str("contentId").unwrap_or("").trim_matches(['<', '>']).into()),
                ("url", a.str("sourceUrl").unwrap_or("").into()),
            ]));
        }
    }
    let person = |j: &Json, answer: &str| {
        let m = j.at("emailAddress");
        Json::obj(vec![("name", m.str("name").unwrap_or("").into()), ("email", m.str("address").unwrap_or("").into()), ("answer", answer.into())])
    };
    let mut people = vec![];
    if !e.at("attendees").arr().is_empty() {
        let boss = e.at("organizer").at("emailAddress").str("address").unwrap_or("").to_lowercase();
        people.push(person(e.at("organizer"), "organizer"));
        for a in e.at("attendees").arr().iter().filter(|a| a.at("emailAddress").str("address").unwrap_or("").to_lowercase() != boss) {
            let answer = match a.at("status").str("response").unwrap_or("") {
                "accepted" => "accepted",
                "declined" => "declined",
                "tentativelyAccepted" => "maybe",
                _ => "no answer",
            };
            people.push(person(a, answer));
        }
    }
    Ok(Json::obj(vec![
        ("notes_html", html.into()),
        ("attachments", Json::Arr(files)),
        ("people", Json::Arr(people)),
        ("join_url", e.at("onlineMeeting").str("joinUrl").unwrap_or("").into()),
        ("web_url", e.str("webLink").unwrap_or("").into()),
    ]))
}
/// Writes an attachment to the file Rusty Explorer names.
fn attachment(host: &Host, p: &Json) -> Result<Json, String> {
    let url = format!("{}/attachments/{}/$value", event_url(p)?, enc(p.str("id").ok_or("no id")?));
    let pr = provider(host);
    let (status, data) = oauth::bytes(host, &pr, "GET", &url, &[], None, true)?;
    if !(200..300).contains(&status) {
        return Err(oauth::api_error(&pr, status, &json::parse(&String::from_utf8_lossy(&data)).unwrap_or(Json::Null)));
    }
    std::fs::write(p.str("path").ok_or("no path")?, data).map_err(|e| e.to_string())?;
    Ok(Json::Obj(vec![]))
}
fn attach(host: &Host, p: &Json) -> Result<Json, String> {
    /// Graph takes up to 3 MB at once, base64 included in the request; more goes in pieces, multiples of 320 KB.
    const WHOLE: usize = 2_900_000;
    const PIECE: usize = 12 * 320 * 1024;
    let url = event_url(p)?;
    let (name, cid) = (p.str("name").unwrap_or("attachment"), p.str("cid").unwrap_or(""));
    let data = std::fs::read(p.str("path").ok_or("no path")?).map_err(|e| e.to_string())?;
    if data.len() <= WHOLE {
        let mut j = Json::obj(vec![("@odata.type", "#microsoft.graph.fileAttachment".into()), ("name", name.into()), ("contentBytes", oauth::base64(&data).into())]);
        if !cid.is_empty() {
            j.set("isInline", true.into());
            j.set("contentId", cid.into());
            j.set("contentType", if data.starts_with(&[0xFF, 0xD8]) { "image/jpeg" } else { "image/png" }.into());
        }
        api(host, "POST", &format!("{url}/attachments"), Some(&j))?;
        return Ok(Json::Obj(vec![]));
    }
    let mut item = Json::obj(vec![("attachmentType", "file".into()), ("name", name.into()), ("size", data.len().into())]);
    if !cid.is_empty() {
        item.set("isInline", true.into());
        item.set("contentId", cid.into());
    }
    let j = api(host, "POST", &format!("{url}/attachments/createUploadSession"), Some(&Json::obj(vec![("AttachmentItem", item)])))?;
    let to = j.str("uploadUrl").ok_or("Microsoft gave no address to send the file to")?;
    let pr = provider(host);
    for (i, piece) in data.chunks(PIECE).enumerate() {
        let at = i * PIECE;
        let h = [format!("Content-Range: bytes {at}-{}/{}", at + piece.len() - 1, data.len()), "Content-Type: application/octet-stream".to_string()];
        let (status, answer) = oauth::bytes(host, &pr, "PUT", to, &h, Some(piece), false)?;
        if !(200..300).contains(&status) {
            return Err(oauth::api_error(&pr, status, &json::parse(&String::from_utf8_lossy(&answer)).unwrap_or(Json::Null)));
        }
    }
    Ok(Json::Obj(vec![]))
}
fn detach(host: &Host, p: &Json) -> Result<Json, String> {
    let url = format!("{}/attachments/{}", event_url(p)?, enc(p.str("id").ok_or("no id")?));
    let pr = provider(host);
    let (status, j) = oauth::call(host, &pr, "DELETE", &url, &[], None)?;
    // already gone is fine
    if (200..300).contains(&status) || status == 404 {
        Ok(Json::Obj(vec![]))
    } else {
        Err(oauth::api_error(&pr, status, &j))
    }
}

fn delete_event(host: &Host, p: &Json) -> Result<Json, String> {
    let id = p.str("id").ok_or("no event id")?;
    let pr = provider(host);
    let (status, j) = oauth::call(host, &pr, "DELETE", &format!("{GRAPH}/me/events/{}", enc(id)), &[], None)?;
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
        return Err("This build has no Microsoft application ID yet: set your own Application (client) ID in this plugin's Settings (docs/plugins.md explains how).".into());
    }
    oauth::sign_in(host, &p)?;
    let who = api(host, "GET", &format!("{GRAPH}/me?$select=displayName,mail,userPrincipalName"), None)
        .ok()
        .and_then(|j| j.str("mail").or(j.str("userPrincipalName")).map(str::to_string))
        .unwrap_or_default();
    if let Err(e) = oauth::signed_in_as(host, &who) {
        show_status(host, "");
        host.refresh(&["calendar"]);
        return Err(e);
    }
    show_status(host, &who);
    host.refresh(&["calendar"]);
    Ok(if who.is_empty() { "Signed in to Microsoft.".into() } else { format!("Signed in as {who}.") })
}

fn show_status(host: &Host, account: &str) {
    host.status(&match account {
        "" => "Not signed in. Use Sign in to Microsoft in this plugin's settings.".to_string(),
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
            "calendar.details" => details(host, p),
            "calendar.attachment" => attachment(host, p),
            "calendar.attach" => attach(host, p),
            "calendar.detach" => detach(host, p),
            "action" => {
                let msg = match p.str("key").unwrap_or("") {
                    "sign_in" => sign_in(host)?,
                    "sign_out" => {
                        oauth::sign_out(host);
                        host.set_setting("account", "");
                        show_status(host, "");
                        host.refresh(&["calendar"]);
                        "Signed out of Microsoft.".into()
                    }
                    k => return Err(format!("Microsoft Calendar has no action {k}")),
                };
                Ok(Json::obj(vec![("message", msg.into())]))
            }
            _ => Err(format!("Microsoft Calendar doesn't know {method}")),
        }
    }
}

fn main() {
    http::set_agent(&format!("RustyExplorer-MicrosoftCalendar/{}", env!("CARGO_PKG_VERSION")));
    rpc::run_exe(Plug);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_events() {
        let timed = json::parse(r#"{"id":"AAMk=","subject":"Standup","isAllDay":false,"start":{"dateTime":"2026-12-07T13:00:00.0000000","timeZone":"UTC"},"end":{"dateTime":"2026-12-07T13:15:00.0000000","timeZone":"UTC"},"location":{"displayName":"Room 2"},"bodyPreview":"hi","@odata.etag":"W/\"x\""}"#).unwrap();
        let e = from_graph(&timed).unwrap();
        assert_eq!(e.str("start"), Some("2026-12-07T13:00:00Z"));
        assert_eq!(e.str("end"), Some("2026-12-07T13:15:00Z"));
        assert_eq!(e.str("location"), Some("Room 2"));
        let day = json::parse(r#"{"id":"b","isAllDay":true,"start":{"dateTime":"2026-12-24T00:00:00.0000000"},"end":{"dateTime":"2026-12-25T00:00:00.0000000"}}"#).unwrap();
        let e = from_graph(&day).unwrap();
        assert_eq!((e.str("start"), e.str("end")), (Some("2026-12-24"), Some("2026-12-25")));
        let g = to_graph(&e, false, false);
        assert_eq!(g.at("start").str("dateTime"), Some("2026-12-24T00:00:00"));
        assert!(g.get("body").is_none());
        let removed = from_graph(&json::parse(r#"{"id":"c","@removed":{"reason":"deleted"}}"#).unwrap()).unwrap();
        assert!(removed.bool("deleted"));
        let back = to_graph(&from_graph(&timed).unwrap(), true, true);
        assert_eq!(back.at("start").str("dateTime"), Some("2026-12-07T13:00:00"));
        assert_eq!(back.at("body").str("content"), Some("hi"));
    }

    #[test]
    fn delta_tokens() {
        assert_eq!(split_token("2:5|https://graph.microsoft.com/x"), Some((5, "https://graph.microsoft.com/x")));
        assert_eq!(split_token("2:5|"), None);
    }
}
