//! Microsoft Calendar for Rusty Explorer (an exe plugin), through Microsoft Graph: personal
//! (Outlook.com) and work or school (Microsoft 365) accounts.
//!
//! * `calendar.calendars`: `/me/calendars` (read-only when `canEdit` is false).
//! * `calendar.events`: `calendarView/delta` over Rusty Explorer's window, then the deltaLink for
//!   the changes; a new full listing twice a day, so the window moves along with the date.
//! * `calendar.create` / `update` / `delete`: the events changed in the clock flyout.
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
        scopes: "offline_access User.Read Calendars.ReadWrite",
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
        ("title", e.str("subject").filter(|s| !s.is_empty()).unwrap_or("(No title)").into()),
        ("start", start.into()),
        ("end", end.into()),
        ("all_day", all_day.into()),
        ("location", e.at("location").str("displayName").unwrap_or("").into()),
        ("notes", e.str("bodyPreview").unwrap_or("").into()),
        ("etag", e.str("@odata.etag").unwrap_or("").into()),
        ("updated", updated.into()),
    ]))
}

/// The plugin API's event -> Graph's fields. `with_body`: Graph only gives a preview of the body
/// (255 characters, no formatting), so it's sent only when the notes really changed.
fn to_graph(ev: &Json, with_body: bool) -> Json {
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
        j.set("body", Json::obj(vec![("contentType", "text".into()), ("content", ev.str("notes").unwrap_or("").into())]));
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
            Ok((evs, next)) => return Ok(Json::obj(vec![("events", Json::Arr(evs)), ("sync_token", format!("2:{at}|{next}").into()), ("full", false.into())])),
            Err(e) if e.contains("HTTP 410") || e.contains("SyncStateNotFound") => {}
            Err(e) => return Err(e),
        }
    }
    let started = time::now();
    let url = format!("{GRAPH}/me/calendars/{}/calendarView/delta?startDateTime={}&endDateTime={}", enc(cal), enc(from), enc(to));
    let (evs, next) = list(host, &url)?;
    let evs: Vec<Json> = evs.into_iter().filter(|e| !e.bool("deleted")).collect();
    Ok(Json::obj(vec![("events", Json::Arr(evs)), ("sync_token", format!("2:{started}|{next}").into()), ("full", true.into())]))
}

/// Events that repeat: the listing has the series and each of its days, and the days may have only
/// their id and times. They take the title, "all day", place and notes of the series, which is not
/// an event itself.
fn whole(host: &Host, raw: Vec<Json>) -> Result<Vec<Json>, String> {
    const FIELDS: [&str; 5] = ["subject", "isAllDay", "location", "bodyPreview", "lastModifiedDateTime"];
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
        api(host, "POST", &format!("{GRAPH}/me/calendars/{}/events", enc(cal)), Some(&to_graph(ev, true)))?
    } else {
        let url = format!("{GRAPH}/me/events/{}", enc(ev.str("id").ok_or("no event id")?));
        let now = api(host, "GET", &format!("{url}?$select=bodyPreview"), None)?;
        let changed = now.str("bodyPreview").unwrap_or("").trim() != ev.str("notes").unwrap_or("").trim();
        api(host, "PATCH", &url, Some(&to_graph(ev, changed)))?
    };
    Ok(Json::obj(vec![("event", from_graph(&j).ok_or("Microsoft answered without the event")?)]))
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
    host.set_setting("account", &who);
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
        let g = to_graph(&e, false);
        assert_eq!(g.at("start").str("dateTime"), Some("2026-12-24T00:00:00"));
        assert!(g.get("body").is_none());
        let removed = from_graph(&json::parse(r#"{"id":"c","@removed":{"reason":"deleted"}}"#).unwrap()).unwrap();
        assert!(removed.bool("deleted"));
        let back = to_graph(&from_graph(&timed).unwrap(), true);
        assert_eq!(back.at("start").str("dateTime"), Some("2026-12-07T13:00:00"));
        assert_eq!(back.at("body").str("content"), Some("hi"));
    }

    #[test]
    fn delta_tokens() {
        assert_eq!(split_token("2:5|https://graph.microsoft.com/x"), Some((5, "https://graph.microsoft.com/x")));
        assert_eq!(split_token("2:5|"), None);
    }
}
