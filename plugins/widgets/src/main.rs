//! Widgets for Rusty Explorer: a clock, meters of the CPU and the GPU, the weather and a picture puzzle, each a small window that stays
//! on the screen where the user puts it.
//!
//! The windows are Rusty Explorer's (panels with `"place": "widget"`, docs/plugins.md): here is what is drawn in them,
//! which it gets as shapes and texts. The icon on the taskbar adds them and lists the ones there are; without it, the button of the
//! Control Panel does (configure.rs).
#![windows_subsystem = "windows"]

#[macro_use]
#[path = "../../../shared/i18n.rs"]
mod i18n;
#[path = "../../../shared/http.rs"]
mod http;
#[path = "../../../shared/json.rs"]
mod json;
#[macro_use]
#[allow(unused_macros)]
#[path = "../../sdk/rpc.rs"]
mod rpc;
#[path = "../../sdk/panel.rs"]
mod panel;
#[path = "../../sdk/win.rs"]
mod reg;
mod art;
mod clock;
mod configure;
mod gpu;
mod meter;
mod puzzle;
mod store;
mod weather;
mod win;

use json::Json;
use panel::{Content, Event, Item, Opt, What};
use rpc::{Host, Plugin};
use std::collections::HashSet;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use store::{Kind, Store, Widget, KINDS};
use weather::{Answer, Ask, Fault};

/// The panel of the icon; the others have the id of their widget.
const MAIN: &str = "main";
/// The one of the weather inside the taskbar.
const BAR: &str = "weather";
const SIZES: [(f32, &str); 4] = [(0.8, "Small"), (1.0, "Normal"), (1.3, "Large"), (1.7, "Very large")];
const WEATHER_EVERY: Duration = Duration::from_secs(30 * 60);
const WEATHER_AGAIN: Duration = Duration::from_secs(5 * 60);
/// While the weather is asked for, it isn't asked again.
const PATIENCE: Duration = Duration::from_secs(4 * 60);

enum Msg {
    Open(String),
    Close(String),
    Closed(String),
    Event(Event),
    Settings,
    /// And how it went, for the log.
    Weather(Ask, Answer, Vec<String>),
    Gpu(Vec<gpu::Card>),
    /// The user gave this widget another size.
    Scale(String, f32),
    /// A picture was chosen for the puzzle of this widget.
    Picture(String, String),
    /// The button of the Control Panel.
    Configure,
    /// An option of its menu, and of which widget.
    Choose(String, String),
}

#[derive(Default)]
struct Widgets {
    tx: Mutex<Option<Sender<Msg>>>,
}

/// Has the user left the icon there?
fn on_taskbar(host: &Host) -> bool {
    host.setting("taskbar") != "0"
}
/// Does the user want the weather inside the taskbar?
fn weather_inside(host: &Host) -> bool {
    host.setting("weather_bar") == "1"
}
fn capabilities(host: &Host, store: &Store) -> Json {
    let color = host.setting("icon").ends_with("in color");
    let mut panels = vec![];
    if on_taskbar(host) {
        panels.push(Json::obj(vec![
            ("id", MAIN.into()),
            ("title", tr!("Widgets").into()),
            ("glyph", "ECA5".into()),
            ("place", "taskbar".into()),
            ("icon", if color { "widgets.exe" } else { "widgets.exe,1" }.into()),
            ("tint", (!color).into()),
        ]));
    }
    if weather_inside(host) {
        panels.push(Json::obj(vec![("id", BAR.into()), ("title", tr!("Weather").into()), ("glyph", Kind::Weather.glyph().into()), ("place", "taskbar".into())]));
    }
    panels.extend(store.list.iter().map(|w| Json::obj(vec![("id", w.id.as_str().into()), ("title", w.kind.name().into()), ("glyph", w.kind.glyph().into()), ("place", "widget".into()), ("resizable", true.into())])));
    Json::obj(vec![("panels", Json::Arr(panels))])
}

impl Plugin for Widgets {
    fn initialize(&self, host: &Arc<Host>, params: &Json) -> Result<Json, String> {
        // only the taskbar shows them
        if params.str("role") != Some("shell") {
            return Ok(Json::obj(vec![("capabilities", Json::obj(vec![("panels", Json::Arr(vec![]))]))]));
        }
        http::set_agent(concat!("RustifyMyWindows/", env!("CARGO_PKG_VERSION")));
        let folder = params.str("data_dir").unwrap_or("").to_string();
        let store = Store::load(&folder);
        let caps = capabilities(host, &store);
        let (tx, rx) = channel();
        *self.tx.lock().unwrap() = Some(tx.clone());
        configure::listen({
            let tx = tx.clone();
            move || tx.send(Msg::Configure).is_ok()
        });
        let host = host.clone();
        std::thread::spawn(move || Work::new(host, store, folder, tx).run(rx));
        Ok(Json::obj(vec![("capabilities", caps)]))
    }
    fn request(&self, _host: &Arc<Host>, method: &str, params: &Json) -> Result<Json, String> {
        if method != "action" || params.str("key") != Some("configure") {
            return Err(format!("unknown method {method}"));
        }
        // (this copy may be the one of the Control Panel, which has no widgets)
        if !configure::ask() {
            return Err(tr!("The taskbar isn't Rusty Explorer's now, so there is nothing to configure.").into());
        }
        Ok(Json::obj(vec![("message", "".into())]))
    }
    // (in the order they were sent)
    fn notification(&self, _host: &Arc<Host>, method: &str, params: &Json) {
        let panel = || params.str("panel").unwrap_or("").to_string();
        let msg = match method {
            "panel.open" => Msg::Open(panel()),
            "panel.close" => Msg::Close(panel()),
            "panel.closed" => Msg::Closed(panel()),
            "panel.scale" => Msg::Scale(panel(), params.num("scale").unwrap_or(1.0) as f32),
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

/// The weather of a place, as far as it is known.
struct Known {
    ask: Ask,
    answer: Option<Answer>,
    /// By the clock of the PC, which goes on while it sleeps.
    asked: SystemTime,
    waiting: bool,
}

struct Work {
    host: Arc<Host>,
    store: Store,
    /// Of the plugin.
    folder: String,
    tx: Sender<Msg>,
    zones: Vec<win::Zone>,
    open: HashSet<String>,
    cpu: win::Cpu,
    /// How busy it was in the last second.
    busy: f32,
    /// The graphics cards, once they are known, and the thread that reads them.
    cards: Option<Vec<gpu::Card>>,
    gpu: Option<Sender<()>>,
    gpu_waits: bool,
    /// The picture on the desktop, while a puzzle shows it: its file, and when it was written.
    desktop: Option<(String, SystemTime)>,
    weather: Vec<Known>,
    meteo: Option<Sender<Ask>>,
    /// What the taskbar was told of the weather, to send only what changed.
    bar: Json,
    /// The last second that was counted for the puzzles.
    second: Instant,
}

impl Work {
    fn new(host: Arc<Host>, store: Store, folder: String, tx: Sender<Msg>) -> Work {
        Work { host, store, folder, tx, zones: win::zones(), open: HashSet::new(), cpu: Default::default(), busy: 0.0, cards: None, gpu: None, gpu_waits: false, desktop: None, weather: vec![], meteo: None, bar: Json::Null, second: Instant::now() }
    }
    fn run(mut self, rx: Receiver<Msg>) {
        loop {
            self.show_bar();
            match rx.recv_timeout(self.wait()) {
                Ok(m) => self.message(m),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.tick();
        }
    }
    fn shown(&self) -> impl Iterator<Item = &Widget> {
        self.store.list.iter().filter(|w| self.open.contains(&w.id))
    }
    /// Until something on the screen has to change by itself.
    fn wait(&self) -> Duration {
        let t = win::now(None);
        let second = 1005 - t.ms.min(999) as u64;
        let ms = self
            .shown()
            .map(|w| match w.kind {
                Kind::Clock if !w.seconds => (59 - t.second.min(59) as u64) * 1000 + second,
                Kind::Puzzle if !w.game.ticking() && w.game.picture == puzzle::DESKTOP => 10_000,
                Kind::Puzzle if !w.game.ticking() => 3_600_000,
                Kind::Weather => 60_000,
                _ => second,
            })
            .chain(weather_inside(&self.host).then_some(60_000))
            .min();
        Duration::from_millis(ms.unwrap_or(3_600_000))
    }
    /// A second may have gone by: messages come in between.
    fn tick(&mut self) {
        let gone = self.second.elapsed().as_millis() as u64;
        if gone < 950 {
            return;
        }
        self.second = Instant::now();
        if self.shown().any(|w| w.kind == Kind::Cpu) {
            self.busy = self.cpu.read();
        }
        if self.shown().any(|w| w.kind == Kind::Gpu) && !self.gpu_waits {
            let tx = self.tx.clone();
            let gpu = self.gpu.get_or_insert_with(|| gpu::start(move |c| _ = tx.send(Msg::Gpu(c))));
            self.gpu_waits = gpu.send(()).is_ok();
        }
        if self.shown().any(|w| w.kind == Kind::Puzzle && w.game.picture == puzzle::DESKTOP) {
            let now = win::desktop_picture().and_then(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p))).map(|(t, p)| (p, t));
            if now != self.desktop {
                self.desktop = now;
                self.show_kind(Kind::Puzzle);
            }
        }
        let open = &self.open;
        for w in self.store.list.iter_mut().filter(|w| w.kind == Kind::Puzzle && w.game.ticking() && open.contains(&w.id)) {
            // (not the hours the PC was asleep)
            w.game.seconds += ((gone + 500) / 1000).min(2) as u32;
        }
        let list: Vec<String> = self.shown().filter(|w| w.kind != Kind::Gpu && (w.kind != Kind::Puzzle || w.game.ticking())).map(|w| w.id.clone()).collect();
        for id in list {
            self.show(&id);
        }
    }

    fn message(&mut self, m: Msg) {
        match m {
            Msg::Open(p) => {
                if self.open.is_empty() {
                    self.second = Instant::now();
                }
                if self.store.list.iter().any(|w| w.id == p && w.kind == Kind::Cpu) {
                    // (from here on, not since the last time)
                    self.cpu.read();
                }
                self.open.insert(p.clone());
                self.show(&p);
            }
            Msg::Close(p) => {
                self.open.remove(&p);
                // (the time of a puzzle is only saved now and then)
                if self.store.list.iter().any(|w| w.id == p && w.kind == Kind::Puzzle) {
                    self.save();
                }
            }
            Msg::Closed(p) => {
                self.store.remove(&p);
                self.open.remove(&p);
                self.changed();
            }
            Msg::Settings => {
                self.declare();
                self.show_all();
            }
            Msg::Weather(ask, answer, notes) => {
                notes.iter().for_each(|n| self.host.log("info", n));
                if let Err(e) = &answer {
                    self.host.log("warn", &e.log());
                }
                if let Some(k) = self.weather.iter_mut().find(|k| k.ask == ask) {
                    k.waiting = false;
                    // what is known stays when there is no connection, for a while
                    let old = matches!(answer, Err(Fault::Failed(..))) && matches!(k.answer, Some(Ok(_))) && k.asked.elapsed().is_ok_and(|t| t < WEATHER_EVERY);
                    if !old {
                        k.answer = Some(answer);
                    }
                }
                self.show_kind(Kind::Weather);
            }
            Msg::Gpu(cards) => {
                self.gpu_waits = false;
                self.cards = Some(cards);
                self.show_kind(Kind::Gpu);
            }
            Msg::Scale(id, scale) => {
                if let Some(w) = self.store.list.iter_mut().find(|w| w.id == id) {
                    w.size = scale.clamp(store::SCALES.0, store::SCALES.1);
                }
                self.save();
                self.show(&id);
                self.show(MAIN);
            }
            Msg::Picture(id, path) => {
                if let Some(w) = self.store.list.iter_mut().find(|w| w.id == id) {
                    w.game.picture = path;
                }
                self.save();
                self.show(&id);
            }
            Msg::Configure => {
                let menu = self.configure_menu();
                let tx = self.tx.clone();
                configure::show(menu, move |id, option| _ = tx.send(Msg::Choose(id, option)));
            }
            Msg::Choose(id, option) => self.choose(&id, &option),
            Msg::Event(e) => match (e.panel.as_str(), e.event) {
                (MAIN, What::Click) => {
                    if let Some(k) = e.item.strip_prefix("add:").and_then(Kind::of) {
                        self.add(k);
                    }
                }
                (MAIN, What::Choose(c)) => self.choose(&e.item, &c),
                (MAIN, What::Toggle(_, on)) => self.put_inside(on),
                (BAR, What::Link) if e.item == "refresh" => self.choose(BAR, "refresh"),
                (BAR, What::Link) if e.item == "remove" => self.put_inside(false),
                (MAIN | BAR, What::Link) => _ = self.host.open_settings(),
                (BAR, What::Choose(p)) => {
                    self.store.bar = p;
                    self.save();
                    self.show(BAR);
                }
                (id, What::Choose(c)) => self.choose(id, &c),
                (id, What::Click) => self.click(id, &e.item),
                _ => {}
            },
        }
    }
    fn save(&self) {
        if let Err(e) = self.store.save() {
            self.host.log("error", &format!("the widgets weren't saved: {e}"));
        }
    }
    /// There are more or less of them.
    fn changed(&mut self) {
        self.save();
        self.declare();
        self.show(MAIN);
    }
    /// Its panels, again. Rusty Explorer forgets the weather inside the taskbar then.
    fn declare(&mut self) {
        if !on_taskbar(&self.host) {
            self.open.remove(MAIN);
        }
        if !weather_inside(&self.host) {
            self.open.remove(BAR);
        }
        self.host.capabilities(capabilities(&self.host, &self.store));
        self.bar = Json::Null;
    }
    fn put_inside(&mut self, on: bool) {
        self.host.set_setting("weather_bar", if on { "1" } else { "0" });
        self.declare();
        self.show(MAIN);
    }
    fn add(&mut self, k: Kind) {
        // (a plugin can have 32 panels)
        if self.store.list.len() >= 30 {
            return self.host.toast(tr!("Widgets"), tr!("There are 30 widgets already: remove one first."), "");
        }
        self.store.add(k);
        self.changed();
    }
    fn click(&mut self, id: &str, item: &str) {
        match item {
            "settings" => _ = self.host.open_settings(),
            "site" => _ = self.host.open_url(weather::SITE),
            "shuffle" | "peek" => self.choose(id, item),
            _ => {
                let Some(at) = item.strip_prefix("tile:").and_then(|n| n.parse().ok()) else { return };
                if let Some(w) = self.store.list.iter_mut().find(|w| w.id == id) {
                    w.game.click(at);
                }
                self.save();
                self.show(id);
            }
        }
    }
    /// An option of the menu of a widget.
    fn choose(&mut self, id: &str, option: &str) {
        let (what, value) = option.split_once(':').unwrap_or((option, ""));
        match what {
            "add" => {
                if let Some(k) = Kind::of(value) {
                    self.add(k);
                }
                return;
            }
            "remove" => {
                self.store.remove(id);
                self.open.remove(id);
                return self.changed();
            }
            "settings" => {
                let _ = self.host.open_settings();
                return;
            }
            "inside" => return self.put_inside(!weather_inside(&self.host)),
            "refresh" => {
                self.weather.retain(|k| k.waiting);
                return self.show_kind(Kind::Weather);
            }
            "pick" => {
                let (tx, id) = (self.tx.clone(), id.to_string());
                std::thread::spawn(move || {
                    if let Some(p) = win::pick_picture() {
                        let _ = tx.send(Msg::Picture(id, p));
                    }
                });
                return;
            }
            _ => {}
        }
        let Some(w) = self.store.list.iter_mut().find(|w| w.id == id) else { return };
        match what {
            "size" => w.size = value.parse().unwrap_or(1.0),
            "face" => w.face = value.into(),
            "seconds" => w.seconds = !w.seconds,
            "date" => w.date = !w.date,
            "zone" => w.zone = value.into(),
            "place" => w.place = value.into(),
            "card" => w.card = value.into(),
            "shuffle" => w.game.shuffle(),
            "peek" => w.game.peek = !w.game.peek && !w.game.solved,
            "picture" => w.game.picture = value.into(),
            "numbers" => w.game.numbers = !w.game.numbers,
            "tiles" => {
                w.game.n = value.parse().unwrap_or(4).clamp(3, 5);
                w.game.shuffle();
            }
            _ => return,
        }
        self.save();
        self.show(id);
        self.show(MAIN);
    }

    // ---- what is shown

    fn show_all(&mut self) {
        for p in self.open.iter().cloned().collect::<Vec<_>>() {
            self.show(&p);
        }
    }
    fn show_kind(&mut self, k: Kind) {
        for id in self.shown().filter(|w| w.kind == k).map(|w| w.id.clone()).collect::<Vec<_>>() {
            self.show(&id);
        }
        if k == Kind::Weather {
            self.show(BAR);
        }
    }
    fn show_bar(&mut self) {
        if !weather_inside(&self.host) {
            return;
        }
        let ask = self.ask(&self.store.bar);
        self.want(&ask);
        let answer = self.weather.iter().find(|k| k.ask == ask).and_then(|k| k.answer.as_ref());
        let report = answer.and_then(|a| a.as_ref().ok());
        let mut j = Json::obj(vec![("panel", BAR.into()), ("tip", report.map_or_else(|| weather::waiting_tip(&ask.place, answer), weather::tip).into())]);
        if let Some(r) = report {
            j.set("canvas", Content::new("").canvas(weather::strip(r)).json().at("canvas").clone());
        }
        if j != self.bar {
            self.host.notify("panel.icon", j.clone());
            self.bar = j;
        }
    }
    /// What a click on it opens.
    fn bar_panel(&mut self) -> Json {
        let ask = self.ask(&self.store.bar);
        self.want(&ask);
        let known = self.weather.iter().find(|k| k.ask == ask).and_then(|k| k.answer.as_ref());
        let mut c = Content::new(tr!("Weather")).canvas(weather::draw(&Widget::new(String::new(), Kind::Weather), &ask.place, ask.metric, known));
        let places = self.places();
        if places.len() > 1 {
            c = c.section("", vec![Item::new("place", tr!("Place")).menu(&ask.place, "places", &ask.place)]).menu("places", places.iter().map(|p| Opt::new(p, p)).collect());
        }
        c.link("refresh", tr!("Read it again")).link("settings", tr!("Settings")).link("remove", tr!("Take it off the taskbar")).json()
    }
    fn show(&mut self, panel: &str) {
        if !self.open.contains(panel) {
            return;
        }
        if panel == MAIN {
            let c = self.main_panel();
            return self.host.panel_update(MAIN, c);
        }
        if panel == BAR {
            let c = self.bar_panel();
            return self.host.panel_update(BAR, c);
        }
        let Some(w) = self.store.list.iter().find(|w| w.id == panel).cloned() else { return };
        let canvas = match w.kind {
            Kind::Clock => clock::draw(&w, &self.zones),
            Kind::Cpu => meter::draw(&w, self.busy, &win::memory()),
            Kind::Gpu => gpu::draw(&w, self.cards.as_deref()),
            Kind::Puzzle => puzzle::draw(&w, &self.folder),
            Kind::Weather => {
                let ask = self.ask(&w.place);
                self.want(&ask);
                let known = self.weather.iter().find(|k| k.ask == ask).and_then(|k| k.answer.as_ref());
                weather::draw(&w, &ask.place, ask.metric, known)
            }
        };
        let content = Content::new(w.kind.name()).canvas(canvas).context(self.menu(&w, true)).json();
        self.host.panel_update(panel, content);
    }
    /// `add`: also what adds another one.
    fn menu(&self, w: &Widget, add: bool) -> Vec<Opt> {
        let mut v = match w.kind {
            Kind::Clock => clock::menu(w, &self.zones),
            Kind::Cpu => vec![],
            Kind::Gpu => gpu::menu(w, self.cards.as_deref()),
            Kind::Weather => weather::menu(w, &self.places()),
            Kind::Puzzle => puzzle::menu(w),
        };
        v.push(Opt::sub(tr!("Size"), SIZES.iter().map(|(k, n)| Opt::new(&format!("size:{k}"), i18n::tr(n)).on((k - w.size).abs() < 0.01)).collect()));
        if add {
            v.push(Opt::sub(tr!("Add a widget"), KINDS.iter().map(|k| Opt::new(&format!("add:{}", k.key()), k.name())).collect()));
        } else {
            v.extend([Opt::line(), Opt::new("remove", tr!("Remove"))]);
        }
        v
    }
    /// What the panel of the icon has, as a menu: each entry with the widget it is for.
    fn configure_menu(&self) -> Vec<configure::Entry> {
        use configure::Entry;
        let add: Vec<Opt> = KINDS.iter().map(|k| Opt::new(&format!("add:{}", k.key()), k.name())).collect();
        let mut v = vec![Entry { widget: String::new(), option: Opt::sub(tr!("Add a widget"), add) }];
        v.push(Entry { widget: String::new(), option: Opt::new("inside", tr!("Weather inside the taskbar")).on(weather_inside(&self.host)) });
        if !self.store.list.is_empty() {
            v.push(Entry { widget: String::new(), option: Opt::line() });
        }
        v.extend(self.store.list.iter().map(|w| {
            let about = self.about(w);
            let name = if about.is_empty() { w.kind.name().to_string() } else { format!("{} \u{2013} {about}", w.kind.name()) };
            Entry { widget: w.id.clone(), option: Opt::sub(&name, self.menu(w, false)) }
        }));
        v
    }
    fn main_panel(&self) -> Json {
        let about = |k: Kind| match k {
            Kind::Clock => tr!("With hands or digits, of any time zone"),
            Kind::Cpu => tr!("How busy the processor and the memory are"),
            Kind::Gpu => tr!("How busy the graphics card is, its memory and temperature"),
            Kind::Weather => tr!("Now and the next days, from Open-Meteo.com"),
            Kind::Puzzle => tr!("Slide the tiles until the picture is whole"),
        };
        let add = KINDS.iter().map(|k| Item::new(&format!("add:{}", k.key()), k.name()).glyph(k.glyph()).detail(about(*k)).click()).collect();
        let mut c = Content::new(tr!("Widgets")).section(tr!("Add a widget"), add);
        let on = weather_inside(&self.host);
        c = c.section(tr!("Inside the taskbar"), vec![Item::new("inside", tr!("Weather")).glyph(Kind::Weather.glyph()).detail(tr!("The sky and how warm it is")).toggles(vec![("on".into(), if on { tr!("On") } else { tr!("Off") }.into(), on)])]);
        if !self.store.list.is_empty() {
            let list = self.store.list.iter().map(|w| Item::new(&w.id, w.kind.name()).glyph(w.kind.glyph()).sub(&self.about(w)).menu(tr!("Options"), &w.id, "")).collect();
            c = c.section(tr!("On your screen"), list);
        }
        for w in &self.store.list {
            c = c.menu(&w.id, self.menu(w, false));
        }
        c.link("settings", tr!("Settings")).json()
    }
    /// What tells it from another one of its kind.
    fn about(&self, w: &Widget) -> String {
        match w.kind {
            Kind::Clock => self.zones.iter().find(|z| z.key == w.zone).map_or(String::new(), |z| win::city(&z.name).to_string()),
            Kind::Weather => self.ask(&w.place).place,
            Kind::Puzzle => format!("{0} \u{00d7} {0}", w.game.n),
            Kind::Gpu => w.card.clone(),
            Kind::Cpu => String::new(),
        }
    }

    // ---- the weather

    fn places(&self) -> Vec<String> {
        self.host.setting("place").split(';').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect()
    }
    /// `place`: the one chosen in a widget. While it isn't in the settings, it is the first.
    fn ask(&self, place: &str) -> Ask {
        let places = self.places();
        let place = places.iter().find(|p| *p == place).or(places.first()).cloned().unwrap_or_default();
        let units = self.host.setting("units");
        let metric = if units.starts_with("Celsius") { true } else if units.starts_with("Fahrenheit") { false } else { win::metric() };
        Ask { place, metric }
    }
    /// Ask for it, unless it is new enough.
    fn want(&mut self, ask: &Ask) {
        if ask.place.is_empty() {
            return;
        }
        let known = self.weather.iter().position(|k| k.ask == *ask);
        if let Some(k) = known.map(|i| &self.weather[i]) {
            let every = if k.waiting { PATIENCE } else if matches!(k.answer, Some(Ok(_)) | Some(Err(Fault::Unknown))) { WEATHER_EVERY } else { WEATHER_AGAIN };
            // (a clock that was set back counts as old)
            if k.asked.elapsed().is_ok_and(|t| t < every) {
                return;
            }
        }
        let answer = known.and_then(|i| self.weather.remove(i).answer);
        self.weather.push(Known { ask: ask.clone(), answer, asked: SystemTime::now(), waiting: true });
        let tx = self.tx.clone();
        let meteo = self.meteo.get_or_insert_with(|| weather::start(move |a, r, notes| _ = tx.send(Msg::Weather(a, r, notes))));
        let _ = meteo.send(ask.clone());
    }
}

/// `--sample <kind> [analog|digital|both|solved]`: a content to look at with `rusty-explorer.exe --panel-shot`.
fn sample(kind: Kind, how: &str) -> String {
    let mut w = Widget::new("w1".into(), kind);
    let folder = std::env::temp_dir().display().to_string();
    let c = match kind {
        Kind::Clock => {
            w.face = if how.is_empty() { "analog".into() } else { how.into() };
            clock::draw(&w, &[])
        }
        Kind::Cpu if how == "real" => meter::draw(&w, 0.37, &win::memory()),
        Kind::Cpu => meter::draw(&w, 0.18, &win::Memory { used: 5 << 29, all: 8 << 30, committed: 33 << 27, from_host: (how == "guest").then_some(6 << 30) }),
        // (`real`: of this PC)
        Kind::Gpu if how == "real" => {
            let (tx, rx) = channel();
            let ask = gpu::start(move |c| _ = tx.send(c));
            let mut cards = vec![];
            for _ in 0..2 {
                let _ = ask.send(());
                cards = rx.recv_timeout(Duration::from_secs(20)).unwrap_or_default();
                std::thread::sleep(Duration::from_secs(1));
            }
            gpu::draw(&w, Some(&cards))
        }
        Kind::Gpu if how == "none" => gpu::draw(&w, Some(&[])),
        Kind::Gpu => gpu::draw(&w, Some(&[gpu::Card { name: "Graphics card".into(), busy: 0.62, memory: (7 << 30, 12 << 30), heat: Some(61.0), clock: Some(1905.0), power: Some(48.0) }])),
        Kind::Puzzle => {
            w.game.peek = art::ours(how) || how == puzzle::DESKTOP;
            if w.game.peek {
                w.game.picture = how.into();
            }
            puzzle::draw(&w, &folder)
        }
        Kind::Weather => {
            let day = |name: &str, code, high, low| weather::Day { name: name.into(), code, high, low };
            let r = weather::Report { place: "London".into(), temperature: 11.0, feels: 7.3, humidity: 78.0, wind: 20.5, code: how.parse().unwrap_or(2), light: true, days: vec![day("Tue", 61, 11.8, 6.9), day("Wed", 0, 11.3, 5.0), day("Thu", 73, 7.3, 3.8), day("Fri", 95, 5.6, 3.1)] };
            // (`strip`: the one inside the taskbar)
            if how == "strip" { weather::strip(&r) } else { weather::draw(&w, "London", true, Some(&Ok(r))) }
        }
    };
    Content::new(kind.name()).canvas(c).json().to_string()
}

fn main() {
    i18n::init("widgets", lang_files!("lang"));
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--sample") {
        let kind = args.get(i + 1).and_then(|k| Kind::of(k)).unwrap_or(Kind::Clock);
        println!("{}", sample(kind, args.get(i + 2).map_or("", |s| s)));
        return;
    }
    rpc::run_exe(Widgets::default());
}
