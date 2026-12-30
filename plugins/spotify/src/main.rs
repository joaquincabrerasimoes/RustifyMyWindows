//! A small player for the Spotify app that is installed: inside the taskbar, in a panel, and on the screen.
//!
//! What is playing comes from Windows (session.rs), which Spotify tells it to for the media keys: there is no account, no
//! key and no connection here. Rusty Explorer has the windows (docs/plugins.md): it gets drawings (draw.rs).
//! The names of what somebody listens to never go to a log.
#![windows_subsystem = "windows"]

#[macro_use]
#[path = "../../../shared/i18n.rs"]
mod i18n;
#[path = "../../../shared/json.rs"]
mod json;
mod draw;
#[path = "../../sdk/panel.rs"]
mod panel;
#[macro_use]
#[allow(unused_macros)]
#[path = "../../sdk/rpc.rs"]
mod rpc;
mod session;

use draw::{Look, DARK, THEME};
use json::Json;
use panel::{Canvas, Content, Event, Opt, What};
use rpc::{Host, Plugin};
use session::{Command, Session, Track};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const NAME: &str = "Spotify";
/// The panel of the icon, and the player on the screen.
const MAIN: &str = "main";
const WIDGET: &str = "player";
const SCALES: (f32, f32) = (0.5, 3.0);

enum Msg {
    Open(String),
    Close(String),
    Closed(String),
    Scale(f32),
    Event(Event),
    Settings,
}

#[derive(Default)]
struct Player {
    tx: Mutex<Option<Sender<Msg>>>,
}

fn on_taskbar(host: &Host) -> bool {
    host.setting("taskbar") != "Nothing"
}
fn on_screen(host: &Host) -> bool {
    host.setting("widget") == "1"
}
fn capabilities(host: &Host) -> Json {
    let color = host.setting("icon").ends_with("in color");
    let mut panels = vec![];
    if on_taskbar(host) {
        panels.push(Json::obj(vec![
            ("id", MAIN.into()),
            ("title", NAME.into()),
            ("glyph", "E8D6".into()),
            ("place", "taskbar".into()),
            ("icon", if color { "spotify.exe" } else { "spotify.exe,1" }.into()),
            ("tint", (!color).into()),
        ]));
    }
    if on_screen(host) {
        panels.push(Json::obj(vec![("id", WIDGET.into()), ("title", NAME.into()), ("glyph", "E8D6".into()), ("place", "widget".into()), ("resizable", true.into())]));
    }
    Json::obj(vec![("panels", Json::Arr(panels))])
}

impl Plugin for Player {
    fn initialize(&self, host: &Arc<Host>, params: &Json) -> Result<Json, String> {
        // only the taskbar shows it
        if params.str("role") != Some("shell") {
            return Ok(Json::obj(vec![("capabilities", Json::obj(vec![("panels", Json::Arr(vec![]))]))]));
        }
        let (tx, rx) = channel();
        *self.tx.lock().unwrap() = Some(tx);
        let folder = params.str("data_dir").unwrap_or("").to_string();
        let caps = capabilities(host);
        let host = host.clone();
        std::thread::spawn(move || Work::new(host, folder).run(rx));
        Ok(Json::obj(vec![("capabilities", caps)]))
    }
    fn request(&self, _host: &Arc<Host>, method: &str, _params: &Json) -> Result<Json, String> {
        Err(format!("unknown method {method}"))
    }
    // (in the order they were sent)
    fn notification(&self, _host: &Arc<Host>, method: &str, params: &Json) {
        let panel = || params.str("panel").unwrap_or("").to_string();
        let msg = match method {
            "panel.open" => Msg::Open(panel()),
            "panel.close" => Msg::Close(panel()),
            "panel.closed" => Msg::Closed(panel()),
            "panel.scale" => Msg::Scale(params.num("scale").unwrap_or(1.0) as f32),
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

struct Work {
    host: Arc<Host>,
    folder: String,
    session: Session,
    now: Option<Track>,
    open: HashSet<String>,
    /// The last that was sent of each, to send only what changed.
    sent: HashMap<&'static str, Json>,
    /// Of the player on the screen.
    scale: f32,
    /// How many times to look again soon: Spotify takes a moment to do what it is told.
    soon: u32,
}

impl Work {
    fn new(host: Arc<Host>, folder: String) -> Work {
        let scale = std::fs::read_to_string(scale_file(&folder)).ok().and_then(|s| s.trim().parse::<f32>().ok()).filter(|k| k.is_finite()).unwrap_or(1.0);
        Work { session: Session::new(&folder), host, folder, now: None, open: HashSet::new(), sent: HashMap::new(), scale: scale.clamp(SCALES.0, SCALES.1), soon: 0 }
    }
    fn run(mut self, rx: Receiver<Msg>) {
        session::init();
        loop {
            if self.wanted() {
                self.now = self.session.read();
                self.show();
            }
            match rx.recv_timeout(self.wait()) {
                Ok(m) => {
                    self.message(m);
                    // (those that came meanwhile, before it is read again)
                    while let Ok(m) = rx.try_recv() {
                        self.message(m);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
    /// Is there anything that shows it?
    fn wanted(&self) -> bool {
        !self.open.is_empty() || self.player_inside()
    }
    fn player_inside(&self) -> bool {
        on_taskbar(&self.host) && self.host.setting("taskbar") != "Only an icon"
    }
    fn wait(&mut self) -> Duration {
        if !self.wanted() {
            return Duration::from_secs(3600);
        }
        if self.soon > 0 {
            self.soon -= 1;
            return Duration::from_millis(300);
        }
        Duration::from_secs(if self.now.as_ref().is_some_and(|t| t.playing) { 1 } else { 2 })
    }

    fn message(&mut self, m: Msg) {
        match m {
            Msg::Open(p) => {
                // (it is waiting for it, also when it is what was sent the last time)
                self.sent.remove(if p == WIDGET { WIDGET } else { MAIN });
                self.open.insert(p);
            }
            Msg::Close(p) => _ = self.open.remove(&p),
            Msg::Closed(p) if p == WIDGET => self.put_on_screen(false),
            Msg::Closed(_) => {}
            Msg::Scale(k) => {
                self.scale = k.clamp(SCALES.0, SCALES.1);
                self.sent.remove(WIDGET);
                if let Err(e) = std::fs::write(scale_file(&self.folder), self.scale.to_string()) {
                    self.host.log("error", &format!("the size of the player wasn't saved: {e}"));
                }
            }
            Msg::Settings => self.declare(),
            Msg::Event(e) => match (e.event, e.item.as_str()) {
                (What::Click, "prev") => self.tell(Command::Previous),
                (What::Click, "toggle") => self.tell(Command::Toggle),
                (What::Click, "next") => self.tell(Command::Next),
                (What::Click, "open") | (What::Link, "open") => self.open_app(),
                (What::Link, "screen") => self.put_on_screen(!on_screen(&self.host)),
                (What::Link, "settings") => _ = self.host.open_settings(),
                (What::Choose(o), _) if o == "open" => self.open_app(),
                (What::Choose(o), _) if o == "settings" => _ = self.host.open_settings(),
                _ => {}
            },
        }
    }
    fn tell(&mut self, c: Command) {
        self.session.command(c);
        self.soon = 5;
    }
    fn open_app(&mut self) {
        if let Err(e) = self.host.open_url("spotify:") {
            self.host.log("error", &format!("Spotify wasn't opened: {e}"));
        }
        self.soon = 5;
    }
    fn put_on_screen(&mut self, on: bool) {
        self.host.set_setting("widget", if on { "1" } else { "0" });
        self.declare();
    }
    /// Its panels, again. Rusty Explorer forgets the player inside the taskbar then.
    fn declare(&mut self) {
        if !on_screen(&self.host) {
            self.open.remove(WIDGET);
        }
        if !on_taskbar(&self.host) {
            self.open.remove(MAIN);
        }
        self.host.capabilities(capabilities(&self.host));
        self.sent.clear();
    }

    // ---- what is shown

    fn show(&mut self) {
        if on_taskbar(&self.host) {
            let mut icon = Json::obj(vec![("panel", MAIN.into()), ("tip", self.now.as_ref().map_or(NAME.to_string(), Track::whole).into())]);
            if let Some(t) = self.now.as_ref().filter(|_| self.player_inside()) {
                icon.set("canvas", drawing(draw::strip(t)));
            }
            self.send("icon", icon);
        }
        if self.open.contains(MAIN) {
            let c = Content::new(NAME)
                .canvas(draw::player(self.now.as_ref(), draw::PANEL_W, &THEME))
                .link("open", tr!("Open Spotify"))
                .link("screen", if on_screen(&self.host) { tr!("Take it off the screen") } else { tr!("Put it on the screen") })
                .link("settings", tr!("Settings"));
            self.send(MAIN, c.json());
        }
        if self.open.contains(WIDGET) {
            let look: &Look = if self.host.setting("look") == "The colors of Windows" { &THEME } else { &DARK };
            let menu = vec![Opt::new("open", tr!("Open Spotify")), Opt::new("settings", tr!("Settings"))];
            let c = Content::new(NAME).canvas(draw::player(self.now.as_ref(), draw::WIDGET_W, look).scale(self.scale)).context(menu);
            self.send(WIDGET, c.json());
        }
    }
    fn send(&mut self, what: &'static str, j: Json) {
        if self.sent.get(what) == Some(&j) {
            return;
        }
        if what == "icon" {
            self.host.notify("panel.icon", j.clone());
        } else {
            self.host.panel_update(what, j.clone());
        }
        self.sent.insert(what, j);
    }
}

fn scale_file(folder: &str) -> String {
    format!(r"{folder}\size.txt")
}
/// As the icon of a panel has it.
fn drawing(c: Canvas) -> Json {
    Content::new("").canvas(c).json().at("canvas").clone()
}

fn main() {
    i18n::init("spotify", lang_files!("lang"));
    let args: Vec<String> = std::env::args().collect();
    // `--sample strip|player|panel|nothing [picture]`: a content to look at with `rusty-explorer.exe --panel-shot`
    if let Some(i) = args.iter().position(|a| a == "--sample") {
        let cover = args.get(i + 2).map(|p| session::Cover { path: p.clone(), cut: [0.0, 0.0, 1.0, 1.0] });
        let t = Track { title: "A song with quite a long name".into(), artist: "Somebody".into(), playing: true, can_prev: true, can_toggle: true, can_next: true, done: Some(0.4), cover };
        let c = match args.get(i + 1).map_or("", |s| s) {
            "strip" => draw::strip(&t),
            "panel" => draw::player(Some(&t), draw::PANEL_W, &THEME),
            "nothing" => draw::player(None, draw::WIDGET_W, &DARK),
            _ => draw::player(Some(&t), draw::WIDGET_W, &DARK),
        };
        println!("{}", Content::new(NAME).canvas(c).json().to_string());
        return;
    }
    rpc::run_exe(Player::default());
}
