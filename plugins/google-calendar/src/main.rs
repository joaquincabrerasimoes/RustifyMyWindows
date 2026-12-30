//! Google Calendar for Rusty Explorer (an exe plugin).
//!
//! * `calendar.calendars`: the user's calendar list (read-only when Google only lets them read).
//! * `calendar.new`: a calendar of the user's own.
//! * `calendar.events`: a full listing of Rusty Explorer's window, then Google's sync tokens for
//!   the changes; a new full listing twice a day, so the window moves along with the date.
//! * `calendar.create` / `update` / `delete`: the events changed in the clock flyout.
//!
//! Sign-in: OAuth with PKCE in the browser (plugins/sdk/oauth.rs). The client ID comes from the
//! settings, or from `CLIENT_ID` below when Rustify My Windows ships one.
#![windows_subsystem = "windows"]

#[macro_use]
#[path = "../../../shared/i18n.rs"]
mod i18n;
#[path = "../../../shared/http.rs"]
mod http;
#[path = "../../../shared/json.rs"]
#[allow(dead_code)]
mod json;
#[path = "../../../shared/links.rs"]
#[allow(dead_code)]
mod links;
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
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Arc;

/// The official Desktop app client of Rustify My Windows, from the environment of the build (empty without it: then
/// users must set their own in the settings).
const CLIENT_ID: &str = match option_env!("RMW_GOOGLE_CLIENT_ID") {
    Some(id) => id,
    None => "",
};
const CLIENT_SECRET: &str = match option_env!("RMW_GOOGLE_CLIENT_SECRET") {
    Some(secret) => secret,
    None => "",
};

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
        extra: "access_type=offline&prompt=select_account%20consent",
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
    } else if no_access(status, &j) {
        // the Calendar window only lacks the account: say why, once, and on the Plugins page
        static SAID: AtomicBool = AtomicBool::new(false);
        host.status(no_access_text());
        if !SAID.swap(true, SeqCst) {
            let who = host.setting("account");
            host.toast(if who.is_empty() { "Google Calendar" } else { &who }, no_access_text(), "");
        }
        Err(oauth::api_error(&p, status, &j))
    } else {
        Err(oauth::api_error(&p, status, &j))
    }
}

/// Google's page has a box for each permission, and signs in without the ones that weren't ticked.
fn no_access(status: u32, j: &Json) -> bool {
    let e = j.at("error");
    let is = |list: &str, reason: &str| e.at(list).arr().iter().any(|x| x.str("reason") == Some(reason));
    status == 403 && (is("errors", "insufficientPermissions") || is("details", "ACCESS_TOKEN_SCOPE_INSUFFICIENT"))
}
fn no_access_text() -> &'static str {
    tr!("Google gave no access to the calendars of this account. Sign in again, and tick the box of Google Calendar on Google's page.")
}

// ------------------------------------------------------------------ events

/// `{date}` or `{dateTime}` of Google -> the plugin API's form, and whether it's all-day.
fn when(j: &Json) -> Option<(String, bool)> {
    if let Some(d) = j.str("date") {
        return Some((d.get(..10)?.to_string(), true));
    }
    Some((time::fmt_utc(time::parse_rfc3339(j.str("dateTime")?)?), false))
}

/// Google's colors of events, by their `colorId` (1 to 11), with the names and shades its calendar shows.
const COLORS: [(&str, &str); 11] = [
    ("Lavender", "#7986CB"), ("Sage", "#33B679"), ("Grape", "#8E24AA"), ("Flamingo", "#E67C73"), ("Banana", "#F6BF26"), ("Tangerine", "#F4511E"),
    ("Peacock", "#039BE5"), ("Graphite", "#616161"), ("Blueberry", "#3F51B5"), ("Basil", "#0B8043"), ("Tomato", "#D50000"),
];
fn color_of(e: &Json) -> Option<&'static (&'static str, &'static str)> {
    COLORS.get(e.str("colorId")?.parse::<usize>().ok()?.checked_sub(1)?)
}

/// The words of a description, which can be HTML.
fn words(html: &str) -> String {
    if !html.contains(['<', '&']) {
        return html.to_string();
    }
    let mut out = String::new();
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let Some(e) = rest[i..].find('>') else {
            rest = &rest[i..];
            break;
        };
        let tag = rest[i + 1..i + e].to_ascii_lowercase();
        let name = tag.trim_start_matches('/').split([' ', '/']).next().unwrap_or("");
        match (name, tag.starts_with('/')) {
            ("br", _) | ("p" | "div" | "li" | "h1" | "h2" | "h3" | "ul" | "ol", true) => {
                if name == "br" || !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            ("li", false) => out.push_str("\u{2022} "),
            _ => {}
        }
        rest = &rest[i + e + 1..];
    }
    out.push_str(rest);
    out.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&").trim_end().to_string()
}

/// Where the video call of an event is joined.
fn meeting(e: &Json) -> &str {
    let video = e.at("conferenceData").at("entryPoints").arr().iter().find(|x| x.str("entryPointType") == Some("video")).and_then(|x| x.str("uri"));
    e.str("hangoutLink").or(video).unwrap_or("")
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
        ("title", e.str("summary").unwrap_or("").into()),
        ("start", start.into()),
        ("end", end.into()),
        ("all_day", all_day.into()),
        ("location", e.str("location").unwrap_or("").into()),
        ("notes", words(e.str("description").unwrap_or("")).into()),
        ("etag", e.str("etag").unwrap_or("").into()),
        ("updated", updated.into()),
        ("tags", Json::Arr(color_of(e).map(|c| c.0.into()).into_iter().collect())),
        ("color", color_of(e).map_or("", |c| c.1).into()),
        ("attachments", (!e.at("attachments").arr().is_empty()).into()),
        ("join_url", meeting(e).into()),
        ("links", Json::Arr(links::in_html(e.str("description").unwrap_or("")).into_iter().map(Json::from).collect())),
        ("series", e.str("recurringEventId").unwrap_or("").into()),
        ("repeat", e.at("recurrence").arr().iter().filter_map(|r| r.as_str()?.strip_prefix("RRULE:")).next().unwrap_or("").into()),
    ]))
}

/// The plugin API's event -> the fields Google takes (create and PATCH). The description and the color
/// only when they're new or the user changed them.
fn to_google(ev: &Json, new: bool) -> Json {
    let changed = |what: &str| new || ev.at("edited").arr().iter().any(|x| x.as_str() == Some(what));
    let all_day = ev.bool("all_day");
    let w = |s: &str| {
        if all_day {
            Json::obj(vec![("date", s.get(..10).unwrap_or(s).into()), ("dateTime", Json::Null), ("timeZone", Json::Null)])
        } else {
            Json::obj(vec![("dateTime", s.into()), ("date", Json::Null), ("timeZone", "UTC".into())])
        }
    };
    let mut j = Json::obj(vec![
        ("summary", ev.str("title").unwrap_or("").into()),
        ("location", ev.str("location").unwrap_or("").into()),
        ("start", w(ev.str("start").unwrap_or(""))),
        ("end", w(ev.str("end").or(ev.str("start")).unwrap_or(""))),
    ]);
    if changed("notes") {
        j.set("description", ev.str("notes_html").filter(|h| !h.is_empty()).or(ev.str("notes")).unwrap_or("").into());
    }
    if changed("tags") {
        let tag = ev.at("tags").arr().first().and_then(|t| t.as_str());
        let id = tag.and_then(|t| COLORS.iter().position(|c| c.0 == t));
        j.set("colorId", id.map_or(Json::Null, |i| (i + 1).to_string().into()));
    }
    let rule = ev.str("repeat").unwrap_or("");
    if !rule.is_empty() && !changed("when") {
        // the times of a series, sent again, undo what was changed on single days
        if let Json::Obj(f) = &mut j {
            f.retain(|x| x.0 != "start" && x.0 != "end");
        }
    } else if !rule.is_empty() {
        // at the time of the clock where the user is, or summer time would move it
        let local = ev.at("local");
        if !all_day {
            for k in ["start", "end"] {
                j.set(k, Json::obj(vec![("dateTime", local.str(k).unwrap_or("").into()), ("date", Json::Null), ("timeZone", local.str("zone").unwrap_or("UTC").into())]));
            }
        }
        j.set("recurrence", Json::Arr(vec![format!("RRULE:{}", google_rule(rule, all_day, ev.str("repeat_until"))).into()]));
    } else if !new && changed("when") {
        j.set("recurrence", Json::Arr(vec![]));
    }
    j
}

/// Google wants the end of a series as a moment in UTC, but as a date when its events are all-day.
fn google_rule(rule: &str, all_day: bool, until: Option<&str>) -> String {
    let part = |p: &str| match until {
        Some(u) if !all_day && p.starts_with("UNTIL=") => format!("UNTIL={}", u.replace(['-', ':'], "")),
        _ => p.to_string(),
    };
    rule.split(';').map(part).collect::<Vec<_>>().join(";")
}

/// Our sync token: `4:<time of the full listing>|<Google's nextSyncToken>`.
fn split_token(t: &str) -> Option<(i64, &str)> {
    // "4:" since events have their links: older tokens start over
    let (at, tok) = t.strip_prefix("4:")?.split_once('|')?;
    Some((at.parse().ok()?, tok)).filter(|x| !x.1.is_empty())
}

fn events(host: &Host, p: &Json) -> Result<Json, String> {
    let cal = p.str("calendar").ok_or(tr!("no calendar"))?;
    let (from, to) = (p.str("from").unwrap_or(""), p.str("to").unwrap_or(""));
    let base = format!("{API}/calendars/{}/events?singleEvents=true&maxResults=2500", enc(cal));
    let fresh = split_token(p.str("sync_token").unwrap_or("")).filter(|(at, _)| time::now() - at < FULL_EVERY);
    // incremental first; Google answers 410 when the token is too old: then a full listing
    if let Some((at, tok)) = fresh {
        match list(host, &format!("{base}&syncToken={}", enc(tok))) {
            Ok((evs, next)) => {
                return Ok(Json::obj(vec![("events", Json::Arr(evs)), ("sync_token", format!("4:{at}|{next}").into()), ("full", false.into())]));
            }
            Err(e) if e.contains("HTTP 410") => {}
            Err(e) => return Err(e),
        }
    }
    let started = time::now();
    let (evs, next) = list(host, &format!("{base}&timeMin={}&timeMax={}", enc(from), enc(to)))?;
    let evs: Vec<Json> = evs.into_iter().filter(|e| !e.bool("deleted")).collect();
    Ok(Json::obj(vec![("events", Json::Arr(evs)), ("sync_token", format!("4:{started}|{next}").into()), ("full", true.into())]))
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
    Err(tr!("Google: too many pages").into())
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
            if c.bool("deleted") || c.bool("hidden") {
                continue;
            }
            out.extend(calendar(c));
        }
        match j.str("nextPageToken") {
            Some(t) if !t.is_empty() => page = t.to_string(),
            _ => break,
        }
    }
    Ok(Json::obj(vec![("calendars", Json::Arr(out)), ("can_create", true.into())]))
}

/// An entry of Google's calendar list -> the plugin API's calendar.
fn calendar(c: &Json) -> Option<Json> {
    let id = c.str("id")?;
    let role = c.str("accessRole").unwrap_or("reader");
    Some(Json::obj(vec![
        ("id", id.into()),
        ("name", c.str("summaryOverride").or(c.str("summary")).unwrap_or(id).into()),
        ("color", c.str("backgroundColor").unwrap_or("").into()),
        ("readonly", matches!(role, "reader" | "freeBusyReader").into()),
        ("tags", Json::Arr(COLORS.iter().map(|c| Json::obj(vec![("name", c.0.into()), ("color", c.1.into())])).collect())),
        ("one_tag", true.into()),
        ("details", true.into()),
        ("attachments", "links".into()),
        ("repeat", true.into()),
    ]))
}
fn new_calendar(host: &Host, p: &Json) -> Result<Json, String> {
    let name = p.str("name").ok_or(tr!("a calendar needs a name"))?;
    let color = p.str("color").unwrap_or("");
    let mut body = Json::obj(vec![("summary", name.into())]);
    if let Some(z) = p.str("zone").filter(|z| !z.is_empty()) {
        body.set("timeZone", z.into());
    }
    let made = api(host, "POST", &format!("{API}/calendars"), Some(&body))?;
    let id = made.str("id").ok_or(tr!("Google answered without the calendar"))?;
    // the color is of the user's list, not of the calendar. It exists by now: without its color it's still fine
    let entry = format!("{API}/users/me/calendarList/{}", enc(id));
    let paint = Json::obj(vec![("backgroundColor", color.to_lowercase().into()), ("foregroundColor", "#ffffff".into())]);
    let c = api(host, "PATCH", &format!("{entry}?colorRgbFormat=true"), Some(&paint)).unwrap_or_else(|e| {
        host.log("warn", &tf!("color of a new calendar: {0}", e));
        Json::obj(vec![("id", id.into()), ("summary", name.into()), ("backgroundColor", color.into()), ("accessRole", "owner".into())])
    });
    Ok(Json::obj(vec![("calendar", calendar(&c).ok_or(tr!("Google answered without the calendar"))?)]))
}

fn write_event(host: &Host, method: &str, p: &Json) -> Result<Json, String> {
    let cal = p.str("calendar").ok_or(tr!("no calendar"))?;
    let ev = p.at("event");
    let mut body = to_google(ev, method == "calendar.create");
    let url = match method {
        "calendar.create" => format!("{API}/calendars/{}/events", enc(cal)),
        _ => format!("{API}/calendars/{}/events/{}", enc(cal), enc(ev.str("id").ok_or(tr!("no event id"))?)),
    };
    if method != "calendar.create" && !body.at("recurrence").arr().is_empty() {
        // the days left out of a series, and those added to it, are lines next to the rule
        let old = api(host, "GET", &format!("{url}?fields=recurrence"), None)?;
        let mut lines = body.at("recurrence").arr().to_vec();
        lines.extend(old.at("recurrence").arr().iter().filter(|l| l.as_str().is_some_and(|l| !l.starts_with("RRULE"))).cloned());
        body.set("recurrence", Json::Arr(lines));
    }
    let j = api(host, if method == "calendar.create" { "POST" } else { "PATCH" }, &url, Some(&body))?;
    Ok(Json::obj(vec![("event", from_google(&j).ok_or(tr!("Google answered without the event"))?)]))
}

// ------------------------------------------------------------------ one event, whole

fn event_url(p: &Json) -> Result<String, String> {
    Ok(format!("{API}/calendars/{}/events/{}", enc(p.str("calendar").ok_or(tr!("no calendar"))?), enc(p.str("event").ok_or(tr!("no event id"))?)))
}
fn details(host: &Host, p: &Json) -> Result<Json, String> {
    let e = api(host, "GET", &event_url(p)?, None)?;
    // lines of a description are lines on Google's page too
    let html = e.str("description").unwrap_or("").replace("\r\n", "\n").replace('\n', "<br>");
    let files = e.at("attachments").arr().iter().filter_map(|a| {
        let url = a.str("fileUrl")?;
        Some(Json::obj(vec![("id", url.into()), ("name", a.str("title").filter(|t| !t.is_empty()).unwrap_or(url).into()), ("url", url.into())]))
    });
    let people = e.at("attendees").arr().iter().filter(|a| !a.bool("resource")).map(|a| {
        let answer = match a.str("responseStatus").unwrap_or("") {
            _ if a.bool("organizer") => "organizer",
            "accepted" => "accepted",
            "declined" => "declined",
            "tentative" => "maybe",
            _ => tr!("no answer"),
        };
        Json::obj(vec![("name", a.str("displayName").unwrap_or("").into()), ("email", a.str("email").unwrap_or("").into()), ("answer", answer.into())])
    });
    Ok(Json::obj(vec![
        ("notes_html", html.into()),
        ("attachments", Json::Arr(files.collect())),
        ("people", Json::Arr(people.collect())),
        ("join_url", meeting(&e).into()),
        ("web_url", e.str("htmlLink").unwrap_or("").into()),
        ("event", from_google(&e).unwrap_or(Json::Null)),
    ]))
}
/// Google keeps links (to files in Drive), and takes the whole list at once.
fn change_links(host: &Host, p: &Json, change: impl FnOnce(&mut Vec<Json>)) -> Result<Json, String> {
    let url = event_url(p)?;
    let mut list = api(host, "GET", &format!("{url}?fields=attachments"), None)?.at("attachments").arr().to_vec();
    change(&mut list);
    if list.len() > 25 {
        return Err(tr!("Google takes 25 attachments at most").into());
    }
    api(host, "PATCH", &format!("{url}?supportsAttachments=true"), Some(&Json::obj(vec![("attachments", Json::Arr(list))])))?;
    Ok(Json::Obj(vec![]))
}
fn attach(host: &Host, p: &Json) -> Result<Json, String> {
    let link = p.str("url").filter(|u| !u.is_empty()).ok_or(tr!("Google Calendar takes links, not files"))?;
    let new = Json::obj(vec![("fileUrl", link.into()), ("title", p.str("name").unwrap_or("").into())]);
    change_links(host, p, |l| l.push(new))
}
fn detach(host: &Host, p: &Json) -> Result<Json, String> {
    let id = p.str("id").ok_or(tr!("no id"))?;
    change_links(host, p, |l| l.retain(|a| a.str("fileUrl") != Some(id)))
}

fn delete_event(host: &Host, p: &Json) -> Result<Json, String> {
    let cal = p.str("calendar").ok_or(tr!("no calendar"))?;
    let id = p.str("id").ok_or(tr!("no event id"))?;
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
        return Err(tr!("This build has no Google client ID yet: set your own OAuth client ID and secret in this plugin's Settings (docs/plugins.md explains how).").into());
    }
    oauth::sign_in(host, &p)?;
    if let Ok((status, j)) = oauth::call(host, &p, "GET", &format!("{API}/users/me/calendarList?maxResults=1"), &[], None) {
        if no_access(status, &j) {
            oauth::sign_out(host);
            host.set_setting("account", "");
            show_status(host, "");
            host.refresh(&["calendar"]);
            return Err(no_access_text().into());
        }
    }
    let who = api(host, "GET", "https://openidconnect.googleapis.com/v1/userinfo", None)
        .ok()
        .and_then(|j| j.str("email").map(str::to_string))
        .unwrap_or_default();
    if let Err(e) = oauth::signed_in_as(host, &who) {
        show_status(host, "");
        host.refresh(&["calendar"]);
        return Err(e);
    }
    show_status(host, &who);
    host.refresh(&["calendar"]);
    Ok(if who.is_empty() { tr!("Signed in to Google.").into() } else { tf!("Signed in as {0}.", who) })
}

fn show_status(host: &Host, account: &str) {
    host.status(&match account {
        "" => tr!("Not signed in. Use Sign in to Google in this plugin's settings.").to_string(),
        a => tf!("Signed in as {0}", a),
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
            "calendar.new" => new_calendar(host, p),
            "calendar.events" => events(host, p),
            "calendar.create" | "calendar.update" => write_event(host, method, p),
            "calendar.delete" => delete_event(host, p),
            "calendar.details" => details(host, p),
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
                        tr!("Signed out of Google.").into()
                    }
                    k => return Err(tf!("Google Calendar has no action {0}", k)),
                };
                Ok(Json::obj(vec![("message", msg.into())]))
            }
            _ => Err(tf!("Google Calendar doesn't know {0}", method)),
        }
    }
}

fn main() {
    i18n::init("google-calendar", lang_files!("lang"));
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
        let g = to_google(&e, true);
        assert_eq!(g.at("start").str("date"), Some("2026-12-24"));
        assert!(g.at("start").at("dateTime").is_null());
    }

    #[test]
    fn permission_not_ticked() {
        let v2 = json::parse(r#"{"error":{"code":403,"errors":[{"reason":"insufficientPermissions"}]}}"#).unwrap();
        let new = json::parse(r#"{"error":{"code":403,"details":[{"reason":"ACCESS_TOKEN_SCOPE_INSUFFICIENT"}]}}"#).unwrap();
        let other = json::parse(r#"{"error":{"code":403,"errors":[{"reason":"rateLimitExceeded"}]}}"#).unwrap();
        assert!(no_access(403, &v2) && no_access(403, &new));
        assert!(!no_access(403, &other) && !no_access(401, &v2));
    }
    #[test]
    fn rules() {
        assert_eq!(google_rule("FREQ=DAILY;UNTIL=20270301", false, Some("2027-03-01T22:59:59Z")), "FREQ=DAILY;UNTIL=20270301T225959Z");
        assert_eq!(google_rule("FREQ=DAILY;UNTIL=20270301", true, Some("2027-03-01T22:59:59Z")), "FREQ=DAILY;UNTIL=20270301");
    }

    #[test]
    fn sync_tokens() {
        assert_eq!(split_token("4:1700000000|abc"), Some((1700000000, "abc")));
        assert_eq!(split_token("4:1700000000|"), None);
        assert_eq!(split_token(""), None);
    }
}
