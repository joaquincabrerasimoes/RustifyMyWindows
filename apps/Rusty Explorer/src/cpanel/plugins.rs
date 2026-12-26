//! The Plugins page of the Rusty Explorer section: installed plugins (on/off, settings, sign-in
//! style buttons, remove) and the ones published on GitHub (install, update). DLL plugins are
//! marked and confirmed before they are turned on, and safe mode is shown.
use super::pages::Ctl;
use super::{own, Cp, Found, FoundIcon, Hot, Page, Pen, WM_PLUGDONE, WM_PLUGLIST};
use crate::app;
use crate::dialogs::{self, Field};
use crate::gfx;
use crate::plugins::manifest::{version_cmp, Kind, Manifest, SettingType};
use crate::plugins::{self as engine, catalog, store, Plugin};
use crate::sys::*;
use crate::util::*;
use std::sync::atomic::Ordering;
use std::sync::Mutex;

/// What can be clicked, with the id of its plugin (the list may change meanwhile).
#[derive(Clone, Debug, PartialEq)]
pub enum Plug {
    Switch(String),
    Settings(String),
    /// A `button` setting: plugin, key.
    Action(String, String),
    Folder(String),
    Remove(String),
    Install(String),
    /// See what is published.
    Look,
    /// The folder with the installed ones.
    AllFolder,
}
/// What is published, once somebody looked.
#[derive(Default)]
pub struct Published {
    list: Option<Result<Vec<catalog::Available>, String>>,
    looking: bool,
}

/// What a plugin is busy with: (its id, text). One at a time in the process, also when the window
/// that started it is closed and opened again.
static BUSY: Mutex<Option<(String, String)>> = Mutex::new(None);
/// Ends the work, however it ends.
struct Job;
impl Drop for Job {
    fn drop(&mut self) {
        *BUSY.lock().unwrap_or_else(|e| e.into_inner()) = None;
        app::FM_WINDOWS.fetch_sub(1, Ordering::SeqCst);
    }
}
/// Runs `f` on a thread. The window shows its message, if it has one, or what went wrong.
fn run(hwnd: HWND, id: &str, what: String, f: impl FnOnce() -> Result<String, String> + Send + 'static) {
    {
        let mut b = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        if b.is_some() {
            return;
        }
        *b = Some((id.to_string(), what.clone()));
    }
    // keeps the process until it is done
    app::FM_WINDOWS.fetch_add(1, Ordering::SeqCst);
    let job = Job;
    std::thread::spawn(move || {
        let job = job;
        com_init();
        let r = f().map_err(|e| format!("{what}: {e}"));
        engine::rescan();
        drop(job);
        post_box(hwnd, WM_PLUGDONE, 0, r);
    });
}

fn find(id: &str) -> Option<Plugin> {
    engine::plugins().into_iter().find(|p| p.m.id == id)
}
fn confirm_dll(hwnd: HWND, name: &str) -> bool {
    let text = format!(
        "{name} is a DLL plugin: it runs inside Rusty Explorer instead of in its own program. That makes it faster, but if it has a bug it can make Rusty Explorer crash or stop responding.\n\n\
         If Rusty Explorer crashes 3 times in a row, it starts in safe mode with every DLL plugin turned off.\n\nTurn it on?"
    );
    message_box(hwnd, &text, "Plugins", MB_YESNO | MB_ICONWARNING) == IDYES
}

/// The installed plugins with all the words, for the search.
pub(super) fn found(matches: &dyn Fn(&str) -> bool) -> Vec<Found> {
    engine::plugins()
        .into_iter()
        .filter(|p| matches(&format!("{} {} plugins", p.m.name, p.m.description)))
        .map(|p| Found { name: p.m.name, on: "Rusty Explorer  \u{203a}  Plugins".into(), icon: FoundIcon::Glyph(p.m.glyph), hot: Hot::Nav(own::page(own::PLUGINS)) })
        .collect()
}

impl Cp {
    /// The page shown is this one.
    pub(super) fn on_plugins(&self) -> bool {
        self.page == own::page(own::PLUGINS)
    }

    /// Everything above the rows of own.rs.
    pub(super) fn draw_plugins(&self, p: &mut Pen) {
        let safe = crate::config::snapshot().plugins_safe_mode;
        p.para("Plugins add features to Rusty Explorer: cloud drives, calendars and more. Most are programs of their own; a DLL runs inside Rusty Explorer.", p.t.dim);
        if safe {
            p.para("Safe mode is on because Rusty Explorer crashed 3 times in a row, so DLL plugins are off. Turn safe mode off below to use them again.", p.t.warn);
        }
        let look = if self.published.looking { "Looking\u{2026}" } else { "Look for new plugins and updates" };
        p.links_flow(&[(look.to_string(), Hot::Plug(Plug::Look)), ("Plugins folder".to_string(), Hot::Plug(Plug::AllFolder))], p.f.ui);

        let installed = engine::plugins();
        let running = engine::running_ids();
        let busy = BUSY.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let busy_with = |id: &str| busy.as_ref().filter(|b| b.0 == id).map(|b| format!("{}\u{2026}", b.1));
        let published: &[catalog::Available] = match &self.published.list {
            Some(Ok(v)) => v,
            _ => &[],
        };

        p.section("Installed");
        if installed.is_empty() {
            p.para("No plugins yet.", p.t.dim);
        }
        for x in &installed {
            let id = &x.m.id;
            let on = engine::is_enabled(x);
            let status = store::status(id);
            let status = if let Some(b) = busy_with(id) {
                b
            } else if !on {
                "Off".into()
            } else if x.m.kind == Kind::Dll && safe {
                "Off in safe mode".into()
            } else if !status.is_empty() {
                status
            } else if running.contains(id) {
                "Running".into()
            } else {
                "Starts when needed".into()
            };
            let mut buttons = vec![];
            if let Some(a) = published.iter().find(|a| a.id == *id && a.manifest.is_some() && version_cmp(&a.version, &x.m.version) == std::cmp::Ordering::Greater) {
                buttons.push((format!("Update to {}", a.version), Hot::Plug(Plug::Install(id.clone()))));
            }
            if x.m.settings.iter().any(|s| s.ty != SettingType::Button) {
                buttons.push(("Settings".into(), Hot::Plug(Plug::Settings(id.clone()))));
            }
            for s in x.m.settings.iter().filter(|s| s.ty == SettingType::Button) {
                buttons.push((s.label.clone(), Hot::Plug(Plug::Action(id.clone(), s.key.clone()))));
            }
            buttons.push(("Open folder".into(), Hot::Plug(Plug::Folder(id.clone()))));
            if x.dir.to_ascii_lowercase().starts_with(&engine::user_dir().to_ascii_lowercase()) {
                buttons.push(("Remove".into(), Hot::Plug(Plug::Remove(id.clone()))));
            }
            p.plugin(&x.m, &x.dir, &status, Ctl::Switch(on), Plug::Switch(id.clone()), &buttons);
        }

        match &self.published.list {
            None => {}
            Some(Err(e)) => {
                p.section("Get plugins");
                p.para(&format!("Couldn't get the list of plugins: {e}"), p.t.warn);
            }
            Some(Ok(v)) => {
                p.section("Get plugins");
                let mut any = false;
                for a in v.iter().filter(|a| !installed.iter().any(|x| x.m.id == a.id)) {
                    let Some(m) = &a.manifest else { continue };
                    any = true;
                    p.plugin(m, "", &busy_with(&a.id).unwrap_or_default(), Ctl::Button("Install".into()), Plug::Install(a.id.clone()), &[]);
                }
                if !any {
                    p.para("There are no other plugins to install.", p.t.dim);
                }
            }
        }
    }

    pub(super) fn plug_listed(&mut self, r: Result<Vec<catalog::Available>, String>) {
        self.published = Published { list: Some(r), looking: false };
        invalidate(self.hwnd);
    }
    pub(super) fn plug_done(&mut self, r: Result<String, String>) {
        invalidate(self.hwnd);
        match r {
            Ok(m) if m.is_empty() => {}
            Ok(m) => {
                message_box(self.hwnd, &m, "Plugins", MB_ICONINFORMATION);
            }
            Err(e) => {
                message_box(self.hwnd, &e, "Plugins", MB_ICONWARNING);
            }
        }
    }

    pub(super) fn plug_act(&mut self, a: Plug) {
        let hwnd = self.hwnd;
        match a {
            Plug::Look => {
                if !self.published.looking {
                    self.published.looking = true;
                    std::thread::spawn(move || {
                        com_init();
                        post_box(hwnd, WM_PLUGLIST, 0, catalog::list());
                    });
                }
            }
            Plug::AllFolder => {
                let d = engine::user_dir();
                let _ = std::fs::create_dir_all(&d);
                crate::fm::open_window(crate::vfs::Loc::Local(d), None);
            }
            Plug::Folder(id) => {
                if let Some(p) = find(&id) {
                    crate::fm::open_window(crate::vfs::Loc::Local(p.dir), None);
                }
            }
            Plug::Switch(id) => {
                let Some(p) = find(&id) else { return };
                let on = !engine::is_enabled(&p);
                if !on || p.m.kind != Kind::Dll || confirm_dll(hwnd, &p.m.name) {
                    engine::set_enabled(&id, on);
                }
            }
            Plug::Settings(id) => {
                if let Some(p) = find(&id) {
                    edit_settings(hwnd, &p);
                }
            }
            Plug::Action(id, key) => {
                let Some(p) = find(&id) else { return };
                let Some(s) = p.m.settings.iter().find(|s| s.key == key) else { return };
                if !engine::is_enabled(&p) {
                    message_box(hwnd, &format!("Turn {} on first.", p.m.name), "Plugins", MB_ICONINFORMATION);
                    return;
                }
                let what = s.label.clone();
                run(hwnd, &id.clone(), what, move || engine::action(&id, &key));
            }
            Plug::Remove(id) => {
                let Some(p) = find(&id) else { return };
                if message_box(hwnd, &format!("Remove {}? Its settings and sign-ins are removed too.", p.m.name), "Plugins", MB_YESNO | MB_ICONQUESTION) == IDYES {
                    catalog::remove(&id);
                    engine::rescan();
                }
            }
            Plug::Install(id) => {
                let Some(Ok(v)) = &self.published.list else { return };
                let Some(a) = v.iter().find(|a| a.id == id).cloned() else { return };
                let Some(m) = &a.manifest else { return };
                let had = find(&id).is_some();
                if !had && m.kind == Kind::Dll && !confirm_dll(hwnd, &m.name) {
                    return;
                }
                let what = format!("{} {}", if had { "Updating" } else { "Installing" }, m.name);
                run(hwnd, &id, what, move || {
                    catalog::install(&a)?;
                    if had {
                        engine::sync();
                    } else {
                        engine::set_enabled(&a.id, true);
                    }
                    // the page shows it
                    Ok(String::new())
                });
            }
        }
        invalidate(hwnd);
    }
}

fn edit_settings(hwnd: HWND, p: &Plugin) {
    let defs: Vec<_> = p.m.settings.iter().filter(|s| s.ty != SettingType::Button).collect();
    // each field, then its help as a note under it (notes wrap; labels don't)
    let fields: Vec<Field> = defs
        .iter()
        .flat_map(|d| {
            let v = store::setting(&p.m, &d.key);
            let label = d.label.as_str();
            let field = match &d.ty {
                SettingType::Secret => Field::password(label, &v),
                SettingType::Toggle => Field::check(label, v == "1"),
                SettingType::Choice(opts) => Field::choice(label, opts.clone(), opts.iter().position(|o| *o == v).unwrap_or(0)),
                _ => Field::text(label, &v),
            };
            std::iter::once(field).chain((!d.help.is_empty()).then(|| Field::Note(d.help.clone())))
        })
        .collect();
    let Some(vals) = dialogs::form(hwnd, &format!("{} settings", p.m.name), &p.m.description, fields, "Save") else { return };
    let vals = vals.into_iter().filter(|v| !matches!(v, dialogs::Value::None));
    for (d, v) in defs.iter().zip(vals) {
        let s = match &d.ty {
            SettingType::Toggle => if v.bool() { "1" } else { "0" }.to_string(),
            SettingType::Choice(opts) => opts.get(v.index()).cloned().unwrap_or_default(),
            _ => v.text(),
        };
        store::set_setting(&p.m, &d.key, &s);
    }
    engine::settings_changed(p);
}

#[link(name = "shell32")]
extern "system" {
    fn SHDefExtractIconW(file: *const u16, index: i32, flags: u32, large: *mut HICON, small: *mut HICON, size: u32) -> i32;
}

/// The icon in the plugin's own file, kept for the next time. None: it has none.
fn file_icon(m: &Manifest, dir: &str, px: i32) -> Option<HICON> {
    type Kept = Vec<((String, String, i32), HICON)>;
    static ICONS: Mutex<Kept> = Mutex::new(Vec::new());
    if dir.is_empty() {
        return None;
    }
    let key = (join_path(dir, &m.entry), m.version.clone(), px);
    let mut v = ICONS.lock().unwrap();
    let icon = match v.iter().find(|x| x.0 == key) {
        Some(x) => x.1,
        None => {
            let mut h: HICON = 0;
            if unsafe { SHDefExtractIconW(wz(&key.0).as_ptr(), 0, 0, &mut h, std::ptr::null_mut(), px as u32) } != 0 {
                h = 0;
            }
            v.push((key, h));
            h
        }
    };
    (icon != 0).then_some(icon)
}

impl Pen<'_> {
    /// A plugin: a row as tall as its texts and buttons need.
    /// `dir`: where it is installed; its file has the icon.
    fn plugin(&mut self, m: &Manifest, dir: &str, status: &str, ctl: Ctl, hot: Plug, buttons: &[(String, Hot)]) {
        let (pad, d) = (self.s(16), self.s(36));
        let right = self.x + self.w - pad;
        let cw = match &ctl {
            Ctl::Button(t) => (gfx::measure(self.dc, self.f.ui, t) + self.s(32)).max(self.s(84)),
            _ => self.s(76),
        };
        let x = self.x + pad + d + self.s(16);
        // beside the control
        let w = (right - cw - pad - x).max(self.s(80));
        let (what, color) = match m.kind {
            Kind::Dll => ("DLL, runs inside Rusty Explorer", self.t.warn),
            Kind::Exe => ("Program, runs on its own", self.t.dim),
        };
        let mut about = m.version.clone();
        for t in [m.author.as_str(), what] {
            if !t.is_empty() {
                about.push_str(&format!("  \u{00b7}  {t}"));
            }
        }
        let height = |s: &str| if s.is_empty() { 0 } else { self.text_height(s, self.f.small, w) + self.s(2) };
        let (ah, dh, sh) = (height(&about), height(&m.description), height(status));
        let top = self.y + self.s(12);
        let texts = top + self.s(22) + ah + dh + sh;
        let flow = self.flow(x, texts + self.s(8), right - x, buttons, self.f.ui);
        let bottom = flow.last().map_or(texts, |r| r.bottom).max(top + d) + self.s(14);
        let r = gfx::rc(self.x, self.y, self.x + self.w, bottom);
        self.y = bottom;
        if r.bottom < self.clip.top || r.top > self.clip.bottom {
            return;
        }
        self.card(&r, false);
        match file_icon(m, dir, d) {
            Some(icon) => crate::thumbs::draw_hicon(self.dc, icon, r.left + pad, top, d),
            None => self.plate(m.glyph, &gfx::rcw(r.left + pad, top, d, d)),
        }
        gfx::label(self.dc, &m.name, &gfx::rcw(x, top, w, self.s(22)), self.t.text, self.f.bold);
        let mut y = top + self.s(22);
        for (text, h, c) in [(about.as_str(), ah, color), (m.description.as_str(), dh, self.t.dim), (status, sh, self.t.accent)] {
            if h > 0 {
                gfx::text(self.dc, text, &gfx::rcw(x, y, w, h), c, self.f.small, DT_WORDBREAK | DT_EDITCONTROL);
                y += h;
            }
        }
        self.control(&ctl, gfx::rcw(right - cw, top, cw, d), true, &|_| Hot::Plug(hot.clone()));
        for (r, (label, hot)) in flow.iter().zip(buttons) {
            self.button(r, label, hot, self.f.ui);
        }
    }
}

/// Reads the plugins on disk again when the page is opened.
pub(super) fn opened(page: &Page) {
    if *page == own::page(own::PLUGINS) {
        engine::rescan();
    }
}
