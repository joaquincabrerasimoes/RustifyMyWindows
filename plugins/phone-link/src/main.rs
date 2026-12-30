//! Phone Link for Rusty Explorer: the panel Windows shows beside its Start menu, as one of ours, which can
//! be pinned to the screen.
//!
//! Phone Link itself does all the talking with the phone. It writes what Start shows in a file
//! (card.rs), which is read here when the panel is open; a click opens the app at that place with its own
//! `ms-phone:` address.
#![windows_subsystem = "windows"]

#[macro_use]
#[path = "../../../shared/i18n.rs"]
mod i18n;
#[path = "../../../shared/json.rs"]
#[allow(dead_code)]
mod json;
#[macro_use]
#[allow(unused_macros)]
#[path = "../../sdk/rpc.rs"]
mod rpc;
#[path = "../../sdk/panel.rs"]
mod panel;
#[path = "../../sdk/win.rs"]
mod win;
mod card;

use card::Card;
use json::Json;
use panel::{Content, Event, Hero, Item, What};
use rpc::{Host, Plugin};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

const PANEL: &str = "phone";
/// Between two looks at the file while the panel is open.
const TICK: Duration = Duration::from_secs(2);
const IDLE: Duration = Duration::from_secs(3600);
/// The app's folder in %LOCALAPPDATA%\Packages, and its program.
const PACKAGE: &str = "Microsoft.YourPhone_8wekyb3d8bbwe";
const PROGRAM: &str = "PhoneExperienceHost.exe";
const APP: &str = "ms-phone:";
const STORE: &str = "https://apps.microsoft.com/detail/9NMPJ99VJBWV";
/// The file is some 80 KB.
const MOST: u64 = 8 << 20;

enum Msg {
    Open,
    Close,
    Event(Event),
    Settings,
}

#[derive(Default)]
struct Phone {
    tx: Mutex<Option<Sender<Msg>>>,
}

fn capabilities(host: &Host) -> Json {
    let color = host.setting("icon").ends_with("in color");
    let icon = if color { "phone-link.exe" } else { "phone-link.exe,1" };
    let p = Json::obj(vec![
        ("id", PANEL.into()),
        ("title", tr!("Phone Link").into()),
        ("glyph", "E8EA".into()),
        ("place", "taskbar".into()),
        ("pinnable", true.into()),
        ("icon", icon.into()),
        ("tint", (!color).into()),
    ]);
    Json::obj(vec![("panels", Json::Arr(vec![p]))])
}

impl Plugin for Phone {
    fn initialize(&self, host: &Arc<Host>, _params: &Json) -> Result<Json, String> {
        let (tx, rx) = channel();
        *self.tx.lock().unwrap() = Some(tx);
        let h = host.clone();
        std::thread::spawn(move || work(&h, rx));
        Ok(Json::obj(vec![("capabilities", capabilities(host))]))
    }
    fn request(&self, _host: &Arc<Host>, method: &str, _params: &Json) -> Result<Json, String> {
        Err(format!("unknown method {method}"))
    }
    // (in the order they were sent)
    fn notification(&self, _host: &Arc<Host>, method: &str, params: &Json) {
        let msg = match method {
            "panel.open" => Msg::Open,
            "panel.close" => Msg::Close,
            "panel.event" => match Event::read(params) {
                Some(e) => Msg::Event(e),
                None => return,
            },
            "settings.changed" => Msg::Settings,
            _ => return,
        };
        if let Some(tx) = self.tx.lock().unwrap().as_ref() {
            let _ = tx.send(msg);
        }
    }
}

// ------------------------------------------------------------------ the app and its file

fn folder() -> String {
    format!(r"{}\Packages\{PACKAGE}", std::env::var("LOCALAPPDATA").unwrap_or_default())
}
fn file() -> String {
    format!(r"{}\LocalState\StartMenu\StartMenuCompanion.json", folder())
}
fn installed() -> bool {
    std::path::Path::new(&folder()).is_dir()
}
/// What the panel depends on: when it changes, it is read and shown again.
#[derive(Clone, PartialEq, Default)]
struct Seen {
    installed: bool,
    running: bool,
    written: Option<(SystemTime, u64)>,
}
fn look() -> Seen {
    let written = std::fs::metadata(file()).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
    Seen { installed: installed(), running: win::process_running(PROGRAM), written }
}
fn read() -> Option<Card> {
    let path = file();
    if std::fs::metadata(&path).ok()?.len() > MOST {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    Some(card::read(&json::parse(text.trim_start_matches('\u{feff}').trim()).ok()?)).filter(|c| !c.name.is_empty() || !c.sections.is_empty())
}

fn work(host: &Arc<Host>, rx: Receiver<Msg>) {
    let mut open = false;
    let mut seen = Seen::default();
    let mut card: Option<Card> = None;
    let mut status = "";
    loop {
        let now = if installed() { "" } else { tr!("Microsoft's Phone Link app isn't installed") };
        if now != status {
            host.status(now);
            status = now;
        }
        let msg = match rx.recv_timeout(if open { TICK } else { IDLE }) {
            Ok(m) => Some(m),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let mut tell = false;
        match msg {
            Some(Msg::Open) => {
                open = true;
                tell = true;
            }
            Some(Msg::Close) => {
                // (what is in it is private: it isn't kept)
                open = false;
                card = None;
                seen = Seen::default();
            }
            Some(Msg::Settings) => {
                host.capabilities(capabilities(host));
                tell = open;
            }
            Some(Msg::Event(e)) => act(host, card.as_ref(), &e),
            None => {}
        }
        if !open {
            continue;
        }
        let new = look();
        if new != seen || tell {
            if new.written != seen.written || card.is_none() {
                // (half written: the one before stays, and it is read again the next time)
                match read() {
                    Some(c) => {
                        card = Some(c);
                        seen = new.clone();
                    }
                    None if new.written.is_none() => {
                        card = None;
                        seen = new.clone();
                    }
                    None => {}
                }
            } else {
                seen = new.clone();
            }
            host.panel_update(PANEL, content(&new, card.as_ref(), host.setting("recent") != "0"));
        }
    }
}

/// The name of a row in the messages: always the same for an address, and says nothing of it.
fn id_of(url: &str) -> String {
    let h = url.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    format!("r{h:x}")
}
fn act(host: &Host, card: Option<&Card>, e: &Event) {
    let url = match (&e.event, e.item.as_str()) {
        (What::Link, "store") => STORE,
        (What::Link, _) => APP,
        (What::Click, item) => {
            // (one that has just gone from the list opens the app)
            let known = card.and_then(|c| std::iter::once(&c.url).chain(c.sections.iter().flat_map(|s| s.rows.iter().map(|r| &r.url))).find(|u| id_of(u) == item));
            known.map_or(APP, |u| u.as_str())
        }
        _ => return,
    };
    if let Err(e) = host.open_url(url) {
        host.log("warn", &tf!("Phone Link didn't open: {0}", e));
    }
}

fn content(now: &Seen, card: Option<&Card>, recent: bool) -> Json {
    let c = Content::new(tr!("Phone Link"));
    if !now.installed {
        return c
            .message(tr!("Phone Link isn't installed"), tr!("This panel shows the phone that Microsoft's Phone Link app is linked to. Install the app, and link your phone in it."))
            .link("store", tr!("Get Phone Link"))
            .json();
    }
    let Some(card) = card else {
        return c.message(tr!("No phone yet"), tr!("Open Phone Link and link your phone. It appears here a moment after it is connected.")).link("open", tr!("Open Phone Link")).json();
    };
    let mut h = Hero::new(if card.name.is_empty() { tr!("Phone") } else { &card.name }).glyph("E8EA").click(&id_of(&card.url));
    if let Some(p) = &card.picture {
        h = h.picture(p);
    }
    if let Some(p) = &card.frame {
        h = h.frame(p);
    }
    if now.running {
        for s in &card.signs {
            h = h.sign(Some(&s.picture), &s.text, &s.tip);
        }
    } else {
        // (the battery and the rest are of the last time)
        h = h.sub(tr!("Phone Link is closed"));
    }
    let mut c = c.hero(h);
    for s in card.sections.iter().filter(|s| recent || s.title.is_empty()) {
        let rows = s.rows.iter().map(|r| {
            let mut i = Item::new(&id_of(&r.url), &r.title).click();
            if !r.detail.is_empty() {
                i = i.detail(&r.detail);
            }
            if let Some(p) = &r.picture {
                i = i.picture(p);
            }
            if r.round {
                i = i.round();
            }
            if r.symbol {
                i = i.tint();
            }
            i
        });
        c = c.section(&s.title, rows.collect());
    }
    c.link("open", tr!("Open Phone Link")).json()
}

/// `--sample`: a content with a made-up phone, to look at with `rusty-explorer.exe --panel-shot`.
fn sample() -> String {
    let row = |title: &str, detail: &str| card::Row { title: title.into(), detail: detail.into(), url: format!("{APP}{title}"), ..Default::default() };
    let card = Card {
        name: tr!("My phone").into(),
        url: APP.into(),
        sections: vec![
            card::Section { title: String::new(), rows: vec![row(tr!("Messages"), ""), row(tr!("Calls"), ""), row(tr!("Send files"), "")] },
            card::Section { title: tr!("Recent").into(), rows: vec![row(tr!("Sample person"), tr!("See you there")), row(tr!("Another person"), tr!("Missed call"))] },
        ],
        ..Default::default()
    };
    content(&Seen { installed: true, running: true, written: None }, Some(&card), true).to_string()
}

fn main() {
    i18n::init("phone-link", lang_files!("lang"));
    if std::env::args().any(|a| a == "--sample") {
        println!("{}", sample());
        return;
    }
    rpc::run_exe(Phone::default());
}
