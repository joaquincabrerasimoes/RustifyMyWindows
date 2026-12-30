//! Microsoft Calendar for Rusty Explorer (an exe plugin), through Microsoft Graph: personal
//! (Outlook.com) and work or school (Microsoft 365) accounts.
//!
//! * `calendar.calendars`: `/me/calendars` (read-only when `canEdit` is false).
//! * `calendar.new`: a calendar of the user's own, next to the others ("My calendars" in Outlook).
//! * `calendar.events`: `calendarView/delta` over Rusty Explorer's window, then the deltaLink for
//!   the changes; a new full listing twice a day, so the window moves along with the date.
//! * `calendar.create` / `update` / `delete`: the events changed in Rusty Explorer. One that repeats has its
//!   rule in the words of iCalendar's RRULE (`rrule`, `recurrence`).
//! * Birthdays: Outlook makes that calendar from the contacts and lets nobody write in it, so a birthday
//!   added there goes to the contact (`add_birthday`), like Outlook itself does.
//! * `calendar.details` / `attachment` / `attach` / `detach`: the formatted body, the files, the guests
//!   and the meeting of one event, asked when its window opens. Outlook's categories are the tags.
//!
//! Sign-in: OAuth with PKCE in the browser (plugins/sdk/oauth.rs), a public client (no secret).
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
        scopes: "offline_access User.Read Calendars.ReadWrite Contacts.ReadWrite MailboxSettings.Read",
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

/// Where the online meeting of an event is joined.
fn meeting(e: &Json) -> &str {
    e.at("onlineMeeting").str("joinUrl").or(e.str("onlineMeetingUrl")).unwrap_or("")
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
    let body = e.at("body").str("content").unwrap_or("");
    let links = if e.at("body").str("contentType") == Some("text") { links::in_text(body) } else { links::in_html(body) };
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
        ("join_url", meeting(e).into()),
        ("links", Json::Arr(links.into_iter().map(Json::from).collect())),
        ("series", e.str("seriesMasterId").unwrap_or("").into()),
        ("repeat", rrule(e.at("recurrence")).into()),
    ]))
}

// ------------------------------------------------------------------ events that repeat

const DAYS: [(&str, &str); 7] = [("monday", "MO"), ("tuesday", "TU"), ("wednesday", "WE"), ("thursday", "TH"), ("friday", "FR"), ("saturday", "SA"), ("sunday", "SU")];
const WEEKS: [(&str, i64); 5] = [("first", 1), ("second", 2), ("third", 3), ("fourth", 4), ("last", -1)];

/// Graph's recurrence -> an RRULE, empty when there is none.
fn rrule(r: &Json) -> String {
    let (p, range) = (r.at("pattern"), r.at("range"));
    let n = |j: &Json, k: &str| j.num(k).unwrap_or(0.0) as i64;
    let names: Vec<&str> = p.at("daysOfWeek").arr().iter().filter_map(|d| d.as_str()).filter_map(|d| DAYS.iter().find(|x| x.0.eq_ignore_ascii_case(d))).map(|x| x.1).collect();
    let nth = || {
        let i = p.str("index").and_then(|i| WEEKS.iter().find(|w| w.0.eq_ignore_ascii_case(i))).map_or(1, |w| w.1);
        match &names[..] {
            [one] => format!(";BYDAY={i}{one}"),
            all => format!(";BYDAY={};BYSETPOS={i}", all.join(",")),
        }
    };
    let day = || match n(p, "dayOfMonth") {
        d @ ..=28 => format!(";BYMONTHDAY={d}"),
        // Outlook takes the last day of a month that doesn't have it
        d => format!(";BYMONTHDAY={};BYSETPOS=-1", (28..=d).map(|x| x.to_string()).collect::<Vec<_>>().join(",")),
    };
    let every = match n(p, "interval") {
        n @ 2.. => format!(";INTERVAL={n}"),
        _ => String::new(),
    };
    let mut s = match p.str("type").unwrap_or("") {
        "daily" => format!("FREQ=DAILY{every}"),
        "weekly" => {
            let first = p.str("firstDayOfWeek").and_then(|d| DAYS.iter().find(|x| x.0.eq_ignore_ascii_case(d))).map_or("SU", |x| x.1);
            format!("FREQ=WEEKLY{every};BYDAY={};WKST={first}", names.join(","))
        }
        "absoluteMonthly" => format!("FREQ=MONTHLY{every}{}", day()),
        "relativeMonthly" => format!("FREQ=MONTHLY{every}{}", nth()),
        "absoluteYearly" => format!("FREQ=YEARLY{every};BYMONTH={}{}", n(p, "month"), day()),
        "relativeYearly" => format!("FREQ=YEARLY{every};BYMONTH={}{}", n(p, "month"), nth()),
        _ => return String::new(),
    };
    match range.str("type").unwrap_or("") {
        "endDate" => s += &format!(";UNTIL={}", range.str("endDate").unwrap_or("").get(..10).unwrap_or("").replace('-', "")),
        "numbered" => s += &format!(";COUNT={}", n(range, "numberOfOccurrences")),
        _ => {}
    }
    s
}

/// An RRULE -> Graph's recurrence, for an event that starts on the date `start`.
fn recurrence(rule: &str, start: &str) -> Result<Json, String> {
    let get = |k: &str| rule.split(';').filter_map(|p| p.split_once('=')).find(|p| p.0 == k).map(|p| p.1);
    let no = || tf!("Microsoft can't repeat an event this way: {0}", rule);
    let date = time::parse_date(start).ok_or(tr!("the event has no date"))?;
    let (_, month, day) = time::civil_from_days(date.div_euclid(86400));
    let month = get("BYMONTH").and_then(|m| m.parse::<i64>().ok()).unwrap_or(month);
    // of "28,29,30,31" the greatest: Outlook goes back to the last day there is
    let day = get("BYMONTHDAY").and_then(|l| l.split(',').filter_map(|d| d.parse::<i64>().ok()).max()).unwrap_or(day);
    let mut index = get("BYSETPOS").and_then(|p| p.parse::<i64>().ok());
    let mut days = vec![];
    for d in get("BYDAY").unwrap_or("").split(',').filter(|d| !d.is_empty()) {
        let name = DAYS.iter().find(|x| d.ends_with(x.1)).ok_or_else(no)?;
        if let Ok(n) = d[..d.len() - 2].parse::<i64>() {
            index = Some(n);
        }
        days.push(Json::from(name.0));
    }
    let relative = !days.is_empty();
    let every: i64 = get("INTERVAL").and_then(|n| n.parse().ok()).unwrap_or(1);
    let mut p = Json::obj(vec![("interval", every.into())]);
    let kind = match get("FREQ").unwrap_or("") {
        "DAILY" if !relative => "daily",
        "WEEKLY" if relative => {
            let first = DAYS.iter().find(|x| Some(x.1) == get("WKST")).map_or("monday", |x| x.0);
            p.set("firstDayOfWeek", first.into());
            "weekly"
        }
        "MONTHLY" if relative => "relativeMonthly",
        "MONTHLY" => "absoluteMonthly",
        "YEARLY" if relative => "relativeYearly",
        "YEARLY" => "absoluteYearly",
        _ => return Err(no()),
    };
    p.set("type", kind.into());
    if kind.starts_with("relative") {
        let w = WEEKS.iter().find(|w| Some(w.1) == index).ok_or_else(no)?;
        p.set("index", w.0.into());
    }
    if relative {
        p.set("daysOfWeek", Json::Arr(days));
    }
    if kind.starts_with("absolute") {
        p.set("dayOfMonth", day.into());
    }
    if kind.ends_with("Yearly") {
        p.set("month", month.into());
    }
    let mut range = Json::obj(vec![("startDate", start.get(..10).unwrap_or(start).into())]);
    if let Some(u) = get("UNTIL").filter(|u| u.len() >= 8 && u.is_ascii()) {
        range.set("type", "endDate".into());
        range.set("endDate", format!("{}-{}-{}", &u[..4], &u[4..6], &u[6..8]).into());
    } else if let Some(n) = get("COUNT").and_then(|n| n.parse::<i64>().ok()) {
        range.set("type", "numbered".into());
        range.set("numberOfOccurrences", n.into());
    } else {
        range.set("type", "noEnd".into());
    }
    Ok(Json::obj(vec![("pattern", p), ("range", range)]))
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

/// Our sync token: `4:<time of the full listing>|<Graph's deltaLink>`.
fn split_token(t: &str) -> Option<(i64, &str)> {
    // "4:" since events have their links: older tokens start over
    let (at, link) = t.strip_prefix("4:")?.split_once('|')?;
    Some((at.parse().ok()?, link)).filter(|x| x.1.starts_with("https://"))
}

fn events(host: &Host, p: &Json) -> Result<Json, String> {
    let cal = p.str("calendar").ok_or(tr!("no calendar"))?;
    let (from, to) = (p.str("from").unwrap_or(""), p.str("to").unwrap_or(""));
    let fresh = split_token(p.str("sync_token").unwrap_or("")).filter(|(at, _)| time::now() - at < FULL_EVERY);
    // the deltaLink first; Graph answers 410 when it's too old: then a full listing
    if let Some((at, link)) = fresh {
        match list(host, link) {
            Ok((mut evs, next)) => {
                paint(&mut evs, &tags());
                return Ok(Json::obj(vec![("events", Json::Arr(evs)), ("sync_token", format!("4:{at}|{next}").into()), ("full", false.into())]));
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
    Ok(Json::obj(vec![("events", Json::Arr(evs)), ("sync_token", format!("4:{started}|{next}").into()), ("full", true.into())]))
}

/// Events that repeat: the listing has the series and each of its days, and the days may have only
/// their id and times. They take the title, "all day", place and notes of the series, which is not
/// an event itself.
fn whole(host: &Host, raw: Vec<Json>) -> Result<Vec<Json>, String> {
    const FIELDS: [&str; 9] = ["subject", "isAllDay", "categories", "hasAttachments", "location", "bodyPreview", "lastModifiedDateTime", "body", "onlineMeeting"];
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
    Err(tr!("Microsoft: too many pages").into())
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
            host.log("warn", &tf!("categories: {0}", e));
            if e.contains("HTTP 403") {
                host.status(&tf!("Signed in as {0}. Sign in again to use the colors of Outlook's categories.", who));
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
            out.extend(calendar(c, &tags));
        }
        match j.str("@odata.nextLink") {
            Some(n) => u = n.to_string(),
            None => break,
        }
    }
    Ok(Json::obj(vec![("calendars", Json::Arr(out)), ("can_create", true.into())]))
}

/// The colors Graph takes for a calendar, and how they look. It gives `hexColor` for some calendars only.
const COLORS: [(&str, &str); 9] = [
    ("lightBlue", "#3B78FF"), ("lightGreen", "#13A10E"), ("lightOrange", "#F7630C"), ("lightYellow", "#EAA300"), ("lightTeal", "#00B7C3"), ("lightPink", "#E3008C"), ("lightBrown", "#8E562E"), ("lightRed", "#D13438"), ("lightGray", "#7A7574"),
];
/// A Graph calendar -> the plugin API's.
fn calendar(c: &Json, tags: &Json) -> Option<Json> {
    let id = c.str("id")?;
    let name = c.str("name").unwrap_or(id);
    let named = || COLORS.iter().find(|x| c.str("color") == Some(x.0)).map(|x| x.1);
    Some(Json::obj(vec![
        ("id", id.into()),
        ("name", name.into()),
        ("color", c.str("hexColor").filter(|h| !h.is_empty()).or_else(named).unwrap_or("").into()),
        ("readonly", (!c.bool("canEdit")).into()),
        ("tags", tags.clone()),
        ("details", true.into()),
        ("attachments", "files".into()),
        ("pictures", true.into()),
        ("repeat", true.into()),
        ("birthdays", (!c.bool("canEdit") && is_birthdays(name)).into()),
    ]))
}
fn new_calendar(host: &Host, p: &Json) -> Result<Json, String> {
    let color = COLORS.iter().find(|c| p.str("color").is_some_and(|x| x.eq_ignore_ascii_case(c.1))).map_or("auto", |c| c.0);
    let body = Json::obj(vec![("name", p.str("name").ok_or(tr!("a calendar needs a name"))?.into()), ("color", color.into())]);
    let c = api(host, "POST", &format!("{GRAPH}/me/calendars"), Some(&body))?;
    Ok(Json::obj(vec![("calendar", calendar(&c, &tags()).ok_or(tr!("Microsoft answered without the calendar"))?)]))
}

/// Graph doesn't say which calendar is the one of the birthdays: only its name does, in the language of
/// the mailbox.
fn is_birthdays(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "birthday", "cumplea\u{f1}os", "anniversaires", "geburtstage", "compleanni", "anivers\u{e1}rios", "verjaardagen", "aniversaris", "urtebetetzeak", "aninovos", "f\u{f6}delsedagar", "f\u{f8}dselsdag", "bursdager", "syntym\u{e4}p\u{e4}iv\u{e4}t",
        "afm\u{e6}lisdagar", "urodziny", "narozeniny", "narodeniny", "sz\u{fc}let\u{e9}snapok", "zile de na\u{219}tere", "do\u{11f}um g\u{fc}nleri", "ro\u{111}endani", "rojstni dnevi", "dzim\u{161}anas dienas", "gimtadieniai", "s\u{fc}nnip\u{e4}evad",
        "дни рождения", "дні народження", "рождени дни", "рођендани", "\u{3b3}\u{3b5}\u{3bd}\u{3ad}\u{3b8}\u{3bb}\u{3b9}\u{3b1}", "生日", "誕生日", "생일", "วันเกิด", "sinh nh\u{1ead}t", "ulang tahun", "hari lahir", "ימי הולדת", "أعياد الميلاد",
    ];
    let name = name.to_lowercase();
    NAMES.iter().any(|n| name.contains(n))
}

/// A birthday goes to the contact with that name, or to a new one; Outlook then shows it in its calendar.
fn add_birthday(host: &Host, ev: &Json) -> Result<Json, String> {
    let name = ev.str("title").map(str::trim).filter(|n| !n.is_empty()).ok_or(tr!("a birthday needs a name"))?;
    let day = ev.str("start").and_then(|s| s.get(..10)).ok_or(tr!("no date"))?;
    // almost noon, as Outlook writes it: the same date in nearly every time zone
    let birthday = Json::obj(vec![("birthday", format!("{day}T11:59:00Z").into())]);
    let ask = |method: &str, url: &str, body: Option<&Json>| {
        api(host, method, url, body).map_err(|e| if e.contains("(HTTP 403)") { tr!("Microsoft needs your permission to add birthdays to your contacts: sign in again in the settings of this plugin, and it will be sent (HTTP 403)").to_string() } else { e })
    };
    let filter = enc(&format!("displayName eq '{0}'", name.replace('\'', "''")));
    let found = ask("GET", &format!("{GRAPH}/me/contacts?$filter={filter}&$select=id,displayName,birthday&$top=10"), None)?;
    let same = |c: &&Json| c.str("birthday").is_some_and(|b| b.get(..10) == Some(day));
    let c = match found.at("value").arr() {
        // sent before, and the answer got lost
        l if l.iter().any(|c| same(&c)) => l.iter().find(same).cloned().unwrap_or(Json::Null),
        // (with several of that name there is no way to know whose it is, so it's a new one)
        [one] if one.str("birthday").is_none() => ask("PATCH", &format!("{GRAPH}/me/contacts/{}", enc(one.str("id").unwrap_or(""))), Some(&birthday))?,
        _ => {
            let mut c = birthday;
            c.set("givenName", name.into());
            c.set("displayName", name.into());
            ask("POST", &format!("{GRAPH}/me/contacts"), Some(&c))?
        }
    };
    let mut e = ev.clone();
    e.set("id", format!("contact:{0}", c.str("id").unwrap_or("")).into());
    Ok(Json::obj(vec![("event", e)]))
}

fn write_event(host: &Host, method: &str, p: &Json) -> Result<Json, String> {
    let cal = p.str("calendar").ok_or(tr!("no calendar"))?;
    let ev = p.at("event");
    let new = method == "calendar.create";
    if new && p.bool("birthday") {
        return add_birthday(host, ev);
    }
    let changed = |what: &str| new || ev.at("edited").arr().iter().any(|x| x.as_str() == Some(what));
    let mut body = to_graph(ev, changed("notes"), changed("tags"));
    let rule = ev.str("repeat").unwrap_or("");
    if !rule.is_empty() && !changed("when") {
        // the times of a series, sent again, undo what was changed on single days
        if let Json::Obj(f) = &mut body {
            f.retain(|x| !["start", "end", "isAllDay"].contains(&x.0.as_str()));
        }
    } else if !rule.is_empty() {
        // at the time of the clock where the user is, or summer time would move it
        let local = ev.at("local");
        let zone = if ev.bool("all_day") { "UTC" } else { local.str("windows_zone").unwrap_or("UTC") };
        for k in ["start", "end"] {
            body.set(k, Json::obj(vec![("dateTime", local.str(k).unwrap_or("").into()), ("timeZone", zone.into())]));
        }
        body.set("recurrence", recurrence(rule, local.str("start").unwrap_or(""))?);
    } else if !new && changed("when") {
        body.set("recurrence", Json::Null);
    }
    let j = if new {
        api(host, "POST", &format!("{GRAPH}/me/calendars/{}/events", enc(cal)), Some(&body))?
    } else {
        api(host, "PATCH", &format!("{GRAPH}/me/events/{}", enc(ev.str("id").ok_or(tr!("no event id"))?)), Some(&body))?
    };
    let mut e = [from_graph(&j).ok_or(tr!("Microsoft answered without the event"))?];
    paint(&mut e, &tags());
    let [e] = e;
    Ok(Json::obj(vec![("event", e)]))
}

// ------------------------------------------------------------------ one event, whole

fn event_url(p: &Json) -> Result<String, String> {
    Ok(format!("{GRAPH}/me/events/{}", enc(p.str("event").ok_or(tr!("no event id"))?)))
}
fn details(host: &Host, p: &Json) -> Result<Json, String> {
    let url = event_url(p)?;
    let e = api(host, "GET", &format!("{url}?$select=subject,isAllDay,start,end,location,bodyPreview,categories,lastModifiedDateTime,seriesMasterId,recurrence,body,hasAttachments,attendees,organizer,isOrganizer,onlineMeeting,webLink"), None)?;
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
                _ => tr!("no answer"),
            };
            people.push(person(a, answer));
        }
    }
    Ok(Json::obj(vec![
        ("notes_html", html.into()),
        ("attachments", Json::Arr(files)),
        ("people", Json::Arr(people)),
        ("join_url", meeting(&e).into()),
        ("web_url", e.str("webLink").unwrap_or("").into()),
        ("event", from_graph(&e).unwrap_or(Json::Null)),
    ]))
}
/// Writes an attachment to the file Rusty Explorer names.
fn attachment(host: &Host, p: &Json) -> Result<Json, String> {
    let url = format!("{}/attachments/{}/$value", event_url(p)?, enc(p.str("id").ok_or(tr!("no id"))?));
    let pr = provider(host);
    let (status, data) = oauth::bytes(host, &pr, "GET", &url, &[], None, true)?;
    if !(200..300).contains(&status) {
        return Err(oauth::api_error(&pr, status, &json::parse(&String::from_utf8_lossy(&data)).unwrap_or(Json::Null)));
    }
    std::fs::write(p.str("path").ok_or(tr!("no path"))?, data).map_err(|e| e.to_string())?;
    Ok(Json::Obj(vec![]))
}
fn attach(host: &Host, p: &Json) -> Result<Json, String> {
    /// Graph takes up to 3 MB at once, base64 included in the request; more goes in pieces, multiples of 320 KB.
    const WHOLE: usize = 2_900_000;
    const PIECE: usize = 12 * 320 * 1024;
    let url = event_url(p)?;
    let (name, cid) = (p.str("name").unwrap_or("attachment"), p.str("cid").unwrap_or(""));
    let data = std::fs::read(p.str("path").ok_or(tr!("no path"))?).map_err(|e| e.to_string())?;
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
    let to = j.str("uploadUrl").ok_or(tr!("Microsoft gave no address to send the file to"))?;
    let pr = provider(host);
    for (i, piece) in data.chunks(PIECE).enumerate() {
        let at = i * PIECE;
        let h = [format!("Content-Range: bytes {0}-{1}/{2}", at, at + piece.len() - 1, data.len()), "Content-Type: application/octet-stream".to_string()];
        let (status, answer) = oauth::bytes(host, &pr, "PUT", to, &h, Some(piece), false)?;
        if !(200..300).contains(&status) {
            return Err(oauth::api_error(&pr, status, &json::parse(&String::from_utf8_lossy(&answer)).unwrap_or(Json::Null)));
        }
    }
    Ok(Json::Obj(vec![]))
}
fn detach(host: &Host, p: &Json) -> Result<Json, String> {
    let url = format!("{}/attachments/{}", event_url(p)?, enc(p.str("id").ok_or(tr!("no id"))?));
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
    let id = p.str("id").ok_or(tr!("no event id"))?;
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
        return Err(tr!("This build has no Microsoft application ID yet: set your own Application (client) ID in this plugin's Settings (docs/plugins.md explains how).").into());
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
    Ok(if who.is_empty() { tr!("Signed in to Microsoft.").into() } else { tf!("Signed in as {0}.", who) })
}

fn show_status(host: &Host, account: &str) {
    host.status(&match account {
        "" => tr!("Not signed in. Use Sign in to Microsoft in this plugin's settings.").to_string(),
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
                        tr!("Signed out of Microsoft.").into()
                    }
                    k => return Err(tf!("Microsoft Calendar has no action {0}", k)),
                };
                Ok(Json::obj(vec![("message", msg.into())]))
            }
            _ => Err(tf!("Microsoft Calendar doesn't know {0}", method)),
        }
    }
}

fn main() {
    i18n::init("microsoft-calendar", lang_files!("lang"));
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
    fn rules() {
        for r in ["FREQ=DAILY;INTERVAL=3", "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE;WKST=MO;UNTIL=20270301", "FREQ=MONTHLY;BYMONTHDAY=27;COUNT=5", "FREQ=MONTHLY;BYMONTHDAY=28,29,30,31;BYSETPOS=-1", "FREQ=MONTHLY;BYDAY=-1SU", "FREQ=YEARLY;BYMONTH=12;BYMONTHDAY=27", "FREQ=YEARLY;BYMONTH=11;BYDAY=4TH"] {
            assert_eq!(rrule(&recurrence(r, "2026-12-27T09:00:00").unwrap()), r);
        }
        assert!(recurrence("FREQ=HOURLY", "2026-12-27").is_err());
        assert_eq!(rrule(&Json::Null), "");
        assert!(is_birthdays("Cumplea\u{f1}os") && is_birthdays("Birthdays") && !is_birthdays("D\u{ed}as festivos de Espa\u{f1}a"));
    }

    #[test]
    fn delta_tokens() {
        assert_eq!(split_token("4:5|https://graph.microsoft.com/x"), Some((5, "https://graph.microsoft.com/x")));
        assert_eq!(split_token("4:5|"), None);
    }
}
