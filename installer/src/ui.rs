//! The installer window, drawn by hand with GDI into a back buffer: one card per app with a
//! checkbox (ticked = should be installed) and one per plugin it carries, the restore point
//! option, a progress log, and the buttons. The work runs on a thread that posts its log lines back.

use crate::catalog::{self, AppDef, APPS};
use crate::ffi::*;
use crate::ops::{self, Plan, Status};
use crate::state;

// with the version: opening a newer installer doesn't just bring an older one's window forward
const CLASS: &str = concat!("RustifyMyWindowsInstaller ", env!("CARGO_PKG_VERSION"));
const WM_APP_LOG: u32 = WM_APP + 1;
const WM_APP_DONE: u32 = WM_APP + 2;
const WM_APP_UPDATES: u32 = WM_APP + 3;

/// The GitHub update check.
enum Online {
    Checking,
    Ready(Vec<crate::update::Update>),
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Row(usize),
    Guide(usize),
    /// (app row, plugin)
    Plugin(usize, usize),
    /// The buttons on an installed app's card.
    Reinstall(usize),
    Uninstall(usize),
    UninstallAll,
    RestorePoint,
    /// The form on GitHub.
    Report,
    /// A setting of the updates.
    Option(&'static str),
    Apply,
    Undo,
    Close,
    Online,
}

struct Row {
    app: &'static AppDef,
    status: Status,
    bundled: bool,
    checked: bool,
    plugins: Vec<PluginRow>,
}

struct PluginRow {
    info: catalog::PluginInfo,
    status: Status,
    checked: bool,
}

impl Row {
    fn enabled(&self) -> bool {
        self.bundled || self.status != Status::NotInstalled
    }
    fn installed(&self) -> bool {
        self.status != Status::NotInstalled
    }
    /// This installer can put it back from scratch (never an older version over a newer one).
    fn can_reinstall(&self) -> bool {
        self.bundled && matches!(self.status, Status::Installed | Status::UpdateAvailable)
    }
}

pub struct Theme {
    pub bg: u32,
    pub card: u32,
    pub card_hover: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub on_accent: u32,
    pub good: u32,
    pub warn: u32,
}

pub const LIGHT: Theme = Theme {
    bg: rgb(243, 243, 243),
    card: rgb(255, 255, 255),
    card_hover: rgb(249, 249, 249),
    border: rgb(222, 222, 222),
    text: rgb(26, 26, 26),
    muted: rgb(98, 98, 98),
    accent: rgb(190, 76, 22),
    accent_hover: rgb(168, 64, 16),
    on_accent: rgb(255, 255, 255),
    good: rgb(16, 124, 16),
    warn: rgb(157, 93, 0),
};

pub const DARK: Theme = Theme {
    bg: rgb(32, 32, 32),
    card: rgb(43, 43, 43),
    card_hover: rgb(50, 50, 50),
    border: rgb(60, 60, 60),
    text: rgb(242, 242, 242),
    muted: rgb(170, 170, 170),
    accent: rgb(234, 112, 52),
    accent_hover: rgb(246, 132, 76),
    on_accent: rgb(20, 20, 20),
    good: rgb(108, 203, 95),
    warn: rgb(252, 196, 72),
};

pub struct Fonts {
    pub title: HGDIOBJ,
    pub head: HGDIOBJ,
    pub body: HGDIOBJ,
    pub small: HGDIOBJ,
}

impl Fonts {
    pub fn new(dpi: u32) -> Fonts {
        let f = |px: i32, weight: i32| {
            let h = -(px * dpi as i32 / 96);
            unsafe { CreateFontW(h, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, CLEARTYPE_QUALITY, 0, wz("Segoe UI").as_ptr()) }
        };
        Fonts { title: f(26, FW_SEMIBOLD), head: f(15, FW_SEMIBOLD), body: f(13, FW_NORMAL), small: f(12, FW_NORMAL) }
    }
    pub fn delete(&self) {
        for o in [self.title, self.head, self.body, self.small] {
            unsafe { DeleteObject(o) };
        }
    }
}

struct Ui {
    hwnd: HWND,
    dpi: u32,
    dark: bool,
    fonts: Fonts,
    rows: Vec<Row>,
    restore_point: bool,
    /// How far the cards are scrolled, in pixels.
    scroll: i32,
    max_scroll: i32,
    /// Height of the part that scrolls, and whether its bar is being dragged.
    view: i32,
    dragging: bool,
    busy: bool,
    log: Vec<String>,
    hover: Option<Hit>,
    hits: Vec<(RECT, Hit)>,
    first_rp: Option<state::RestorePoint>,
    /// This installer replaces the one in Program Files.
    new_installer: bool,
    online: Online,
    /// Apps to offer to start (`AppDef.relaunch`) when the running job succeeds.
    relaunch: Vec<&'static AppDef>,
    /// The running job uninstalls the desktop on screen (Rusty Explorer).
    leaving_shell: bool,
}

static mut UI: *mut Ui = std::ptr::null_mut();

fn ui() -> Option<&'static mut Ui> {
    unsafe { UI.as_mut() }
}

pub fn system_dark() -> bool {
    reg_open(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", KEY_READ)
        .and_then(|k| reg_get_dword(&k, "AppsUseLightTheme"))
        .map(|v| v == 0)
        .unwrap_or(false)
}

impl Ui {
    fn s(&self, v: i32) -> i32 {
        v * self.dpi as i32 / 96
    }

    fn t(&self) -> &'static Theme {
        if self.dark {
            &DARK
        } else {
            &LIGHT
        }
    }

    fn refresh(&mut self, uninstall_mode: Option<bool>) {
        let any_installed = APPS.iter().any(|a| ops::status(a) != Status::NotInstalled);
        let old: Vec<(&str, bool)> = self.rows.iter().map(|r| (r.app.id, r.checked)).collect();
        let old_plugins: Vec<(&str, bool)> = self.rows.iter().flat_map(|r| r.plugins.iter().map(|p| (p.info.id, p.checked))).collect();
        self.rows = APPS
            .iter()
            .map(|app| {
                let status = ops::status(app);
                let bundled = catalog::has_payload(app);
                let checked = match uninstall_mode {
                    Some(true) => false,
                    // first run: everything that can be installed, but what is experimental; later: what is installed
                    Some(false) => if any_installed { status != Status::NotInstalled } else { bundled && !app.experimental },
                    None => old.iter().find(|(id, _)| *id == app.id).map(|o| o.1).unwrap_or(status != Status::NotInstalled),
                };
                let plugins = catalog::plugins(app)
                    .into_iter()
                    .map(|info| {
                        let status = ops::plugin_status(app, info.id);
                        let keep = status != Status::NotInstalled || ops::moved_out(app).contains(&info.id);
                        let checked = match uninstall_mode {
                            Some(true) => false,
                            // first run: all of them; later: the installed ones
                            Some(false) => !any_installed || keep,
                            None => old_plugins.iter().find(|(id, _)| *id == info.id).map(|o| o.1).unwrap_or(keep),
                        };
                        PluginRow { info, status, checked }
                    })
                    .collect();
                Row { app, status, bundled, checked: checked && (bundled || status != Status::NotInstalled), plugins }
            })
            .collect();
        self.first_rp = state::State::load().first_restore_point().cloned();
        self.new_installer = state::replaces_installed_installer();
        if uninstall_mode == Some(false) && any_installed {
            self.log = vec![tr!("Rustify My Windows is already installed on this computer.").into()];
            let n = self.rows.iter().filter(|r| r.status == Status::UpdateAvailable).count();
            if n > 0 || self.new_installer {
                self.log.push(tf!("Update brings {0}; your settings and plugins stay.", match (n, self.new_installer) {
                    (0, _) => tr!("the installer up to date").to_string(),
                    (1, _) => tr!("1 app up to date").to_string(),
                    _ => tf!("{0} apps up to date", n),
                }));
            } else {
                self.log.push(tr!("It is up to date. Reinstall puts it back from scratch; your settings stay.").into());
            }
        }
    }

    fn plan(&self) -> Plan {
        let mut p = Plan { restore_point: self.restore_point, ..Default::default() };
        for r in &self.rows {
            match (r.checked, r.status) {
                (true, Status::NotInstalled) | (true, Status::UpdateAvailable) if r.bundled => p.install.push(r.app.id),
                (false, s) if s != Status::NotInstalled => p.remove.push(r.app.id),
                _ => {}
            }
            // plugins only matter while their app stays (removing it takes them along)
            if r.checked && (r.bundled || r.status != Status::NotInstalled) {
                for pl in &r.plugins {
                    match (pl.checked, pl.status) {
                        (true, Status::NotInstalled) | (true, Status::UpdateAvailable) => p.plugins_add.push(pl.info.id),
                        (false, s) if s != Status::NotInstalled => p.plugins_remove.push(pl.info.id),
                        _ => {}
                    }
                }
            }
        }
        if p.is_empty() && self.new_installer {
            // only the installer itself: nothing in Windows changes
            p.restore_point = false;
        }
        p.installer = self.new_installer;
        p
    }

    /// Put these apps back from scratch, with the plugins ticked under them.
    fn reinstall_plan(&self, rows: &[usize]) -> Plan {
        let mut p = Plan { restore_point: self.restore_point, installer: self.new_installer, ..Default::default() };
        for r in rows.iter().map(|&i| &self.rows[i]).filter(|r| r.can_reinstall()) {
            p.install.push(r.app.id);
            for pl in r.plugins.iter().filter(|_| r.checked) {
                match (pl.checked, pl.status) {
                    (true, Status::NotInstalled) => p.plugins_add.push(pl.info.id),
                    (false, s) if s != Status::NotInstalled => p.plugins_remove.push(pl.info.id),
                    _ => {}
                }
            }
        }
        p.reinstall = p.install.clone();
        p
    }

    fn reinstallable(&self) -> Vec<usize> {
        (0..self.rows.len()).filter(|&i| self.rows[i].can_reinstall()).collect()
    }

    /// The main button has something to do: the ticked changes, or else a reinstall.
    fn can_apply(&self) -> bool {
        !self.busy && (!self.plan().is_empty() || !self.reinstallable().is_empty())
    }

    fn apply(&mut self) {
        let plan = self.plan();
        if plan.is_empty() {
            self.reinstall(&self.reinstallable());
        } else {
            self.start(plan);
        }
    }

    fn reinstall(&mut self, rows: &[usize]) {
        let plan = self.reinstall_plan(rows);
        if plan.install.is_empty() {
            return;
        }
        let names = plan.install.iter().filter_map(|i| catalog::find(i)).map(|a| format!("{} {}", a.name, catalog::version(a))).collect::<Vec<_>>().join("\n");
        let msg = tf!("Reinstall from scratch?\n\n{0}\n\nThe installed files are deleted and put back, and set up again in Windows. Your settings and files stay.", names);
        if message_box(self.hwnd, &msg, tr!("Rustify My Windows"), MB_YESNO | MB_ICONQUESTION) == IDYES {
            self.start(plan);
        }
    }

    fn uninstall(&mut self, ids: Vec<&'static str>) {
        if ids.is_empty() {
            return;
        }
        let names = ids.iter().filter_map(|i| catalog::find(i)).map(|a| a.name).collect::<Vec<_>>().join("\n");
        let msg = tf!("Uninstall?\n\n{0}\n\nWindows goes back to its own apps for what these replaced. Your settings and files stay, in case you install again.", names);
        if message_box(self.hwnd, &msg, tr!("Rustify My Windows"), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) == IDYES {
            self.start(Plan { remove: ids, restore_point: self.restore_point, ..Default::default() });
        }
    }

    fn apply_label(&self) -> &'static str {
        let p = self.plan();
        let any_installed = self.rows.iter().any(|r| r.status != Status::NotInstalled);
        if p.is_empty() {
            if self.reinstallable().is_empty() { tr!("Nothing to change") } else { tr!("Reinstall") }
        } else if p.installer && p.install.is_empty() && p.remove.is_empty() && p.plugins_add.is_empty() && p.plugins_remove.is_empty() {
            tr!("Update")
        } else if p.install.is_empty() && p.remove.is_empty() {
            tr!("Apply changes")
        } else if p.remove.is_empty() && !any_installed {
            tr!("Install")
        } else if p.install.is_empty() && p.remove.len() == self.rows.iter().filter(|r| r.status != Status::NotInstalled).count() {
            tr!("Uninstall")
        } else if p.remove.is_empty() && p.plugins_remove.is_empty() && self.rows.iter().all(|r| !p.install.contains(&r.app.id) || r.status == Status::UpdateAvailable) {
            tr!("Update")
        } else {
            tr!("Apply changes")
        }
    }

    fn invalidate(&self) {
        unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
    }

    // ---- drawing -----------------------------------------------------------------------------

    fn paint(&mut self, dc: HDC, w: i32, h: i32) {
        let t = self.t();
        self.hits.clear();
        fill(dc, &RECT::new(0, 0, w, h), t.bg);
        let pad = self.s(28);
        let mut y = pad - self.s(4) - self.scroll;
        let inner = RECT::new(pad, 0, w - pad, h);

        let version = env!("CARGO_PKG_VERSION");
        let stage = crate::update::stage(version);
        let vtext = if stage.is_empty() { tf!("Installer {0}", version) } else { tf!("Installer {0} ({1})", version, stage) };
        text(dc, &RECT::new(inner.left, y, inner.right, y + self.s(40)), &vtext, self.fonts.small, t.muted, DT_SINGLELINE | DT_RIGHT | DT_VCENTER);
        y += text(dc, &RECT::new(inner.left, y, inner.right, y + self.s(40)), tr!("Rustify My Windows"), self.fonts.title, t.text, DT_SINGLELINE);
        y += self.s(2);
        y += text(
            dc,
            &RECT::new(inner.left, y, inner.right, h),
            tr!("Rust replacements for parts of Windows. Tick the apps you want installed and untick the ones to remove. A System Restore point is made first, so every change can be undone."),
            self.fonts.body,
            t.muted,
            DT_WORDBREAK,
        );
        y += self.s(10);
        y = self.paint_online(dc, inner.left, inner.right, y) + self.s(12);

        // app cards
        for i in 0..self.rows.len() {
            y = self.paint_row(dc, i, inner.left, inner.right, y) + self.s(8);
        }

        // restore point option
        y += self.s(6);
        let cb = self.s(20);
        let opt = RECT::new(inner.left, y, inner.right, y + cb + self.s(4));
        let hovered = self.hover == Some(Hit::RestorePoint) && !self.busy;
        self.checkbox(dc, inner.left + self.s(16), y + self.s(2), self.restore_point, !self.busy, hovered);
        text(dc, &RECT::new(inner.left + self.s(16) + cb + self.s(12), y, inner.right, y + cb + self.s(4)), tr!("Create a System Restore point before changing anything"), self.fonts.body, t.text, DT_SINGLELINE | DT_VCENTER);
        self.hits.push((opt, Hit::RestorePoint));
        y = opt.bottom;
        // how it looks for updates; the same as on the Updates page of Rusty Explorer's Control Panel
        if state::installed_installer().is_some() {
            let check = crate::update::setting("check");
            let list = [("check", tr!("Look for updates automatically (a small program in the background)"), check, true), ("auto", tr!("Install updates automatically, without asking"), crate::service::on(), check), ("notify", tr!("Notifications about updates"), crate::update::setting("notify"), check)];
            for (key, label, on, enabled) in list {
                y += self.s(6);
                let r = RECT::new(inner.left, y, inner.right, y + cb + self.s(4));
                let enabled = enabled && !self.busy;
                self.checkbox(dc, inner.left + self.s(16), y + self.s(2), on, enabled, enabled && self.hover == Some(Hit::Option(key)));
                text(dc, &RECT::new(inner.left + self.s(16) + cb + self.s(12), y, inner.right, r.bottom), label, self.fonts.body, if enabled { t.text } else { t.muted }, DT_SINGLELINE | DT_VCENTER);
                if enabled {
                    self.hits.push((r, Hit::Option(key)));
                }
                y = r.bottom;
            }
        }
        y += self.s(10);
        let label = tr!("Report a bug on GitHub");
        let (tw, th) = measure(dc, label, self.fonts.body);
        let r = RECT::new(inner.left + self.s(16), y, inner.left + self.s(16) + tw, y + th);
        text(dc, &r, label, self.fonts.body, if self.hover == Some(Hit::Report) { t.accent_hover } else { t.accent }, DT_SINGLELINE);
        self.hits.push((r, Hit::Report));
        y = r.bottom + self.s(14);

        // footer buttons
        let bh = self.s(34);
        let by = h - pad - bh + self.s(6);
        // on a small screen everything above the log scrolls
        let view = by - self.s(98);
        self.max_scroll = (y + self.scroll - view).max(0);
        self.view = view;
        if self.max_scroll > 0 {
            fill(dc, &RECT::new(0, view, w, h), t.bg);
            self.hits.retain(|(r, _)| r.top < view);
            for (r, _) in &mut self.hits {
                r.bottom = r.bottom.min(view);
            }
            let bar = view * view / (view + self.max_scroll);
            let top = (view - bar) * self.scroll.min(self.max_scroll) / self.max_scroll;
            fill(dc, &RECT::new(w - self.s(6), top, w - self.s(3), top + bar), t.muted);
            y = view;
        }
        if self.scroll > self.max_scroll {
            self.scroll = self.max_scroll;
            self.invalidate();
        }
        let label = if self.busy { tr!("Working…") } else { self.apply_label() };
        let enabled = self.can_apply();
        let bw = self.button_width(dc, label);
        let apply = RECT::new(inner.right - bw, by, inner.right, by + bh);
        self.button(dc, &apply, label, true, enabled, Hit::Apply);
        let cw = self.button_width(dc, tr!("Close"));
        let close = RECT::new(apply.left - self.s(8) - cw, by, apply.left - self.s(8), by + bh);
        self.button(dc, &close, tr!("Close"), false, !self.busy, Hit::Close);
        if self.first_rp.is_some() {
            let l = tr!("Undo with System Restore…");
            let uw = self.button_width(dc, l);
            let undo = RECT::new(inner.left, by, inner.left + uw, by + bh);
            self.button(dc, &undo, l, false, !self.busy, Hit::Undo);
        }
        // everything unticked: the main button already says Uninstall
        if self.rows.iter().any(|r| r.installed()) && label != tr!("Uninstall") {
            let l = tr!("Uninstall all");
            let uw = self.button_width(dc, l);
            let r = RECT::new(close.left - self.s(8) - uw, by, close.left - self.s(8), by + bh);
            self.button(dc, &r, l, false, !self.busy, Hit::UninstallAll);
        }

        // log
        let log = RECT::new(inner.left, y, inner.right, by - self.s(14));
        if log.bottom - log.top > self.s(30) {
            round_rect(dc, &log, self.s(6), t.card, t.border);
            let lh = self.s(18);
            let lines_fit = ((log.bottom - log.top - self.s(16)) / lh).max(0) as usize;
            let placeholder = [tr!("Progress appears here.").to_string()];
            let lines: &[String] = if self.log.is_empty() { &placeholder } else { &self.log };
            let start = lines.len().saturating_sub(lines_fit);
            let mut ly = log.top + self.s(8);
            let failed = tr!("Failed: {0}").split("{0}").next().unwrap_or("");
            for l in &lines[start..] {
                let c = if self.log.is_empty() || l.starts_with(failed) || l.starts_with("  ") { t.muted } else { t.text };
                let c = if l == tr!("Done.") { t.good } else { c };
                text(dc, &RECT::new(log.left + self.s(12), ly, log.right - self.s(12), ly + lh), l, self.fonts.small, c, DT_SINGLELINE | DT_END_ELLIPSIS);
                ly += lh;
            }
        }
    }

    fn paint_row(&mut self, dc: HDC, i: usize, left: i32, right: i32, y: i32) -> i32 {
        let t = self.t();
        let (s16, s12) = (self.s(16), self.s(12));
        let cb = self.s(20);
        let tx = left + s16 + cb + self.s(14);
        let tr = right - s16;
        let row = &self.rows[i];
        let enabled = row.enabled() && !self.busy;
        let (status_text, status_color) = match (row.status, row.bundled) {
            (Status::Installed | Status::Newer, _) => (tf!("Installed {0}", state::State::load().version_of(row.app.id).filter(|v| *v != state::UNKNOWN_VERSION).unwrap_or("")).trim().to_string(), t.good),
            (Status::UpdateAvailable, _) => (tf!("Update to {0}", catalog::version(row.app)), t.accent),
            (Status::NotInstalled, true) => (tf!("Version {0}", catalog::version(row.app)), t.muted),
            (Status::NotInstalled, false) => (if catalog::MANAGER_ONLY { tr!("Not available offline") } else { tr!("Not in this build") }.to_string(), t.muted),
        };
        // measure
        let badge_w = measure(dc, &status_text, self.fonts.small).0 + self.s(20);
        let head_h = self.s(22);
        let sum_h = measure_wrapped(dc, row.app.summary, self.fonts.body, tr - tx);
        let chg_h = measure_wrapped(dc, row.app.changes, self.fonts.small, tr - tx);
        let warning = if row.app.warning.is_empty() { String::new() } else { format!("\u{26A0} {}", row.app.warning) };
        let warn_h = if warning.is_empty() { 0 } else { self.s(6) + measure_wrapped(dc, &warning, self.fonts.small, tr - tx) };
        let plugin_h = self.s(26);
        let plugins_h = if row.plugins.is_empty() { 0 } else { self.s(10) + self.s(20) + plugin_h * row.plugins.len() as i32 };
        let card = RECT::new(left, y, right, y + s12 + head_h + self.s(2) + sum_h + self.s(4) + chg_h + self.s(22) + warn_h + plugins_h + s12 + self.s(2));
        let hovered = self.hover == Some(Hit::Row(i)) && enabled;
        round_rect(dc, &card, self.s(8), if hovered { t.card_hover } else { t.card }, t.border);
        self.checkbox(dc, left + s16, y + s12 + self.s(1), row.checked, enabled, hovered);
        // buttons of an installed app, left of its version
        let mut bx = tr - badge_w - self.s(8);
        let mut buttons: Vec<(RECT, &str, Hit)> = Vec::new();
        for (on, label, hit) in [(row.installed(), tr!("Uninstall"), Hit::Uninstall(i)), (row.can_reinstall(), tr!("Reinstall"), Hit::Reinstall(i))] {
            if on {
                let w = measure(dc, label, self.fonts.small).0 + self.s(20);
                buttons.push((RECT::new(bx - w, y + s12 - self.s(1), bx, y + s12 + head_h + self.s(1)), label, hit));
                bx -= w + self.s(6);
            }
        }
        let mut ty = y + s12;
        let name_color = if row.enabled() { t.text } else { t.muted };
        text(dc, &RECT::new(tx, ty, bx - self.s(4), ty + head_h), row.app.name, self.fonts.head, name_color, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
        if row.app.experimental {
            let label = tr!("Experimental");
            let x = tx + measure(dc, row.app.name, self.fonts.head).0 + self.s(10);
            let tag = RECT::new(x, ty + self.s(1), x + measure(dc, label, self.fonts.small).0 + self.s(20), ty + head_h - self.s(1));
            if tag.right < bx {
                round_rect(dc, &tag, tag.bottom - tag.top, t.bg, t.warn);
                text(dc, &tag, label, self.fonts.small, t.warn, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
            }
        }
        let badge = RECT::new(tr - badge_w, ty + self.s(1), tr, ty + head_h - self.s(1));
        round_rect(dc, &badge, badge.bottom - badge.top, t.bg, t.border);
        text(dc, &badge, &status_text, self.fonts.small, status_color, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
        ty += head_h + self.s(2);
        text(dc, &RECT::new(tx, ty, tr, ty + sum_h), row.app.summary, self.fonts.body, name_color, DT_WORDBREAK);
        ty += sum_h + self.s(4);
        text(dc, &RECT::new(tx, ty, tr, ty + chg_h), row.app.changes, self.fonts.small, t.muted, DT_WORDBREAK);
        ty += chg_h;
        let guide = tf!("Learn more about {0}", row.app.name);
        let link = RECT::new(tx, ty + self.s(2), (tx + measure(dc, &guide, self.fonts.small).0 + self.s(8)).min(tr), ty + self.s(21));
        text(dc, &link, &guide, self.fonts.small, t.accent, DT_SINGLELINE | DT_VCENTER);
        ty += self.s(22);
        if !warning.is_empty() {
            ty += self.s(6);
            text(dc, &RECT::new(tx, ty, tr, card.bottom), &warning, self.fonts.small, t.warn, DT_WORDBREAK);
            ty += warn_h - self.s(6);
        }
        self.hits.push((card, Hit::Row(i)));
        self.hits.push((link, Hit::Guide(i)));
        for (r, label, hit) in buttons {
            let hot = self.hover == Some(hit) && !self.busy;
            round_rect(dc, &r, self.s(6), if hot { t.border } else { t.card }, t.border);
            text(dc, &r, label, self.fonts.small, if self.busy { t.muted } else { t.text }, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
            self.hits.push((r, hit));
        }
        // its plugins, each with its own box; usable while the app is ticked
        if !row.plugins.is_empty() {
            ty += self.s(10);
            text(dc, &RECT::new(tx, ty, tr, ty + self.s(20)), tr!("Plugins (you can turn each one on or off in the Control Panel, under Rustify My Windows)"), self.fonts.small, t.muted, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
            ty += self.s(20);
            let app_on = row.checked && row.enabled();
            let n = self.s(18);
            for j in 0..self.rows[i].plugins.len() {
                let pl = &self.rows[i].plugins[j];
                let enabled = app_on && !self.busy;
                let hovered = self.hover == Some(Hit::Plugin(i, j)) && enabled;
                let line = RECT::new(tx - self.s(4), ty, tr, ty + plugin_h);
                if hovered {
                    round_rect(dc, &line, self.s(6), t.card_hover, t.card_hover);
                }
                self.small_checkbox(dc, tx, ty + (plugin_h - n) / 2, pl.checked && app_on, enabled, hovered, n);
                let nx = tx + n + self.s(10);
                let name_w = measure(dc, &pl.info.name, self.fonts.body).0;
                let (badge, badge_c) = match pl.status {
                    Status::Installed | Status::Newer => (tr!("Installed").to_string(), t.good),
                    Status::UpdateAvailable => (tf!("Update to {0}", pl.info.version), t.accent),
                    Status::NotInstalled => (tf!("Version {0}", pl.info.version), t.muted),
                };
                let bw = measure(dc, &badge, self.fonts.small).0;
                text(dc, &RECT::new(nx, ty, nx + name_w, ty + plugin_h), &pl.info.name, self.fonts.body, if app_on { t.text } else { t.muted }, DT_SINGLELINE | DT_VCENTER);
                text(dc, &RECT::new(tr - bw - self.s(6), ty, tr - self.s(6), ty + plugin_h), &badge, self.fonts.small, badge_c, DT_SINGLELINE | DT_VCENTER | DT_RIGHT);
                let dx = nx + name_w + self.s(10);
                text(dc, &RECT::new(dx, ty, tr - bw - self.s(18), ty + plugin_h), &crate::i18n::of(&pl.info.description), self.fonts.small, t.muted, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                if enabled {
                    self.hits.push((line, Hit::Plugin(i, j)));
                }
                ty += plugin_h;
            }
        }
        card.bottom
    }

    /// The GitHub update line; returns its bottom.
    fn paint_online(&mut self, dc: HDC, left: i32, right: i32, y: i32) -> i32 {
        let t = self.t();
        let bh = self.s(28);
        let (msg, color, button) = match &self.online {
            Online::Checking => (tr!("Checking GitHub for updates…").to_string(), t.muted, false),
            Online::Failed(e) => (tf!("Could not check GitHub for updates: {0}", e), t.muted, false),
            Online::Ready(u) if u.is_empty() => (tr!("Everything installed is up to date with GitHub.").to_string(), t.muted, false),
            Online::Ready(u) => (
                tf!("Updates on GitHub: {0}", u.iter().map(|u| format!("{} {} \u{2192} {}", u.name, u.from, u.to)).collect::<Vec<_>>().join(", ")),
                t.accent,
                true,
            ),
        };
        let label = tr!("Download and install");
        let bw = if button { self.button_width(dc, label) } else { 0 };
        let text_right = if button { right - bw - self.s(12) } else { right };
        let th = measure_wrapped(dc, &msg, self.fonts.small, text_right - left).max(self.s(16));
        let h = th.max(if button { bh } else { 0 });
        text(dc, &RECT::new(left, y + (h - th) / 2, text_right, y + h), &msg, self.fonts.small, color, DT_WORDBREAK);
        if button {
            let r = RECT::new(right - bw, y + (h - bh) / 2, right, y + (h - bh) / 2 + bh);
            self.button(dc, &r, label, false, !self.busy, Hit::Online);
        }
        y + h
    }

    fn checkbox(&self, dc: HDC, x: i32, y: i32, checked: bool, enabled: bool, hovered: bool) {
        let t = self.t();
        let n = self.s(20);
        let r = RECT::new(x, y, x + n, y + n);
        let color = if !enabled { t.border } else if hovered { t.accent_hover } else { t.accent };
        if checked {
            round_rect(dc, &r, self.s(5), color, color);
            let pts = [
                POINT { x: x + n * 5 / 20, y: y + n * 10 / 20 },
                POINT { x: x + n * 8 / 20, y: y + n * 13 / 20 },
                POINT { x: x + n * 15 / 20, y: y + n * 6 / 20 },
            ];
            unsafe {
                let pen = CreatePen(PS_SOLID, self.s(2).max(2), if enabled { t.on_accent } else { t.card });
                let old = SelectObject(dc, pen);
                Polyline(dc, pts.as_ptr(), 3);
                SelectObject(dc, old);
                DeleteObject(pen);
            }
        } else {
            round_rect(dc, &r, self.s(5), t.card, if enabled { t.muted } else { t.border });
        }
    }

    /// A checkbox of size `n` (the plugin lines).
    fn small_checkbox(&self, dc: HDC, x: i32, y: i32, checked: bool, enabled: bool, hovered: bool, n: i32) {
        let t = self.t();
        let r = RECT::new(x, y, x + n, y + n);
        let color = if !enabled { t.border } else if hovered { t.accent_hover } else { t.accent };
        if checked {
            round_rect(dc, &r, self.s(4), color, color);
            let pts = [POINT { x: x + n * 5 / 20, y: y + n * 10 / 20 }, POINT { x: x + n * 8 / 20, y: y + n * 13 / 20 }, POINT { x: x + n * 15 / 20, y: y + n * 6 / 20 }];
            unsafe {
                let pen = CreatePen(PS_SOLID, self.s(2).max(2), if enabled { t.on_accent } else { t.card });
                let old = SelectObject(dc, pen);
                Polyline(dc, pts.as_ptr(), 3);
                SelectObject(dc, old);
                DeleteObject(pen);
            }
        } else {
            round_rect(dc, &r, self.s(4), t.card, if enabled { t.muted } else { t.border });
        }
    }

    fn button_width(&self, dc: HDC, label: &str) -> i32 {
        measure(dc, label, self.fonts.body).0 + self.s(36)
    }

    fn button(&mut self, dc: HDC, r: &RECT, label: &str, primary: bool, enabled: bool, hit: Hit) {
        let t = self.t();
        let hovered = enabled && self.hover == Some(hit);
        let (fill_c, border, fg) = match (primary, enabled) {
            (true, true) => (if hovered { t.accent_hover } else { t.accent }, if hovered { t.accent_hover } else { t.accent }, t.on_accent),
            (_, false) => (t.bg, t.border, t.muted),
            (false, true) => (if hovered { t.card_hover } else { t.card }, t.border, t.text),
        };
        round_rect(dc, r, self.s(6), fill_c, border);
        text(dc, r, label, self.fonts.body, fg, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
        if enabled {
            self.hits.push((*r, hit));
        }
    }

    fn scroll_to(&mut self, to: i32) {
        let to = to.clamp(0, self.max_scroll);
        if to != self.scroll {
            self.scroll = to;
            self.hover = None;
            self.invalidate();
        }
    }
    /// The scroll bar follows the mouse, held at its middle.
    fn drag_to(&mut self, y: i32) {
        let bar = self.view * self.view / (self.view + self.max_scroll).max(1);
        self.scroll_to((y - bar / 2) * self.max_scroll / (self.view - bar).max(1));
    }
    fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|h| h.1)
    }

    // ---- actions -----------------------------------------------------------------------------

    fn click(&mut self, hit: Hit) {
        if self.busy {
            return;
        }
        match hit {
            Hit::Guide(i) => {
                let lang = if crate::i18n::code() == "es" { "es/" } else { "" };
                ops::open_url(&format!("https://github.com/{}/blob/main/docs/guide/{}{}.md", crate::update::REPO, lang, self.rows[i].app.id));
            }
            Hit::Row(i) => {
                if self.rows[i].enabled() {
                    self.rows[i].checked = !self.rows[i].checked;
                }
            }
            Hit::Plugin(i, j) => {
                if self.rows[i].checked && self.rows[i].enabled() {
                    let p = &mut self.rows[i].plugins[j];
                    p.checked = !p.checked;
                }
            }
            Hit::RestorePoint => self.restore_point = !self.restore_point,
            Hit::Report => ops::open_url(&format!("https://github.com/{}/issues/new?template=bug_report.yml&program={}&version={}", crate::update::REPO, crate::http::form_encode(state::PRODUCT), env!("CARGO_PKG_VERSION"))),
            Hit::Option("auto") => {
                let on = !crate::service::on();
                self.run_job(move |post| crate::service::set(on, &mut |l| post(l)));
            }
            Hit::Option(key) => {
                crate::update::set_setting(key, !crate::update::setting(key));
                crate::watch::start();
            }
            Hit::Reinstall(i) => self.reinstall(&[i]),
            Hit::Uninstall(i) => self.uninstall(vec![self.rows[i].app.id]),
            Hit::UninstallAll => self.uninstall(ops::installed_ids()),
            Hit::Apply => self.apply(),
            Hit::Undo => self.undo(),
            Hit::Online => self.update_online(),
            Hit::Close => unsafe {
                DestroyWindow(self.hwnd);
            },
        }
        self.invalidate();
    }

    fn undo(&mut self) {
        let Some(rp) = self.first_rp.clone() else { return };
        let installed = ops::installed_ids();
        let msg = tf!("This {0}restores Windows to the restore point made before Rustify My Windows was first installed:\n\n#{1}  {2}\n{3}\n\nEverything changed in Windows after that point is undone too, including programs installed and settings changed since. Your documents are not affected.\n\nWindows restarts to finish. Save your work first.\n\nContinue?", if installed.is_empty() { "" } else { tr!("uninstalls every Rustify My Windows app, then ") }, rp.seq, state::format_time(rp.time), rp.desc);
        if message_box(self.hwnd, &msg, tr!("Undo with System Restore"), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) != IDYES {
            return;
        }
        self.start(Plan { remove: installed, rollback: Some(rp.seq), ..Default::default() });
    }

    /// Download and install what GitHub has newer, one administrator prompt.
    fn update_online(&mut self) {
        let Online::Ready(updates) = &self.online else { return };
        if updates.is_empty() {
            return;
        }
        let updates = updates.clone();
        self.relaunch = APPS.iter().filter(|a| !a.relaunch.is_empty() && updates.iter().any(|u| u.id == a.id)).collect();
        let restore_point = self.restore_point;
        self.run_job(move |post| {
            post(tr!("Updating from GitHub…"));
            crate::update::run_newest(&["update=all".into(), format!("rp={}", restore_point as u8)], &mut |l| post(l))
        });
    }

    fn start(&mut self, mut plan: Plan) {
        if plan.is_empty() && plan.rollback.is_none() {
            return;
        }
        // unstable apps: say so once more before they are first installed
        let risky: Vec<&AppDef> = self.rows.iter().filter(|r| r.status == Status::NotInstalled && plan.install.contains(&r.app.id) && !r.app.warning.is_empty()).map(|r| r.app).collect();
        for app in risky {
            let msg = tf!("{0}\n\n{1}\n\nInstall it anyway?", app.name, app.warning);
            if message_box(self.hwnd, &msg, tr!("Rustify My Windows"), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) != IDYES {
                return;
            }
        }
        let driver = crate::cldflt::status();
        if plan.plugins_add.contains(&crate::cldflt::PLUGIN) && driver != crate::cldflt::Status::Running {
            let how = if driver == crate::cldflt::Status::MissingFiles { tr!("Its files are restored with Windows' own repair tools, which download them from Windows Update. That can take 10 minutes or more, and it may not work on a stripped-down Windows.") } else { tr!("It only has to be turned on.") };
            let msg = tf!("The OneDrive Sync plugin shows files that are only online with Windows' cloud files driver (cldflt), which is {0}.\n\n{1}\n\nRepair it now? Without it the plugin still works, but downloads every file.", driver.text(), how);
            plan.cldflt = message_box(self.hwnd, &msg, tr!("Rustify My Windows"), MB_YESNO | MB_ICONQUESTION) == IDYES;
        }
        self.relaunch = APPS.iter().filter(|a| !a.relaunch.is_empty() && plan.install.contains(&a.id)).collect();
        // rolling Windows back restarts it anyway
        self.leaving_shell = plan.rollback.is_none() && plan.remove.contains(&"rusty-explorer") && ops::rusty_shell_running();
        self.run_job(move |post| {
            post(&format!("{}\u{2026}", plan.describe().trim_start_matches("Rustify My Windows: ")));
            ops::apply(&plan, &mut |l| post(l))
        });
    }

    /// Run `job` on a thread; it reports lines through `post` and ends with a result.
    fn run_job(&mut self, job: impl FnOnce(&dyn Fn(&str)) -> Result<(), String> + Send + 'static) {
        self.busy = true;
        self.log.clear();
        let hwnd = self.hwnd;
        std::thread::spawn(move || {
            let post = |s: &str| {
                let b = Box::into_raw(Box::new(s.to_string()));
                unsafe { PostMessageW(hwnd, WM_APP_LOG, 0, b as isize) };
            };
            let r = job(&post);
            let b = Box::into_raw(Box::new(r));
            unsafe { PostMessageW(hwnd, WM_APP_DONE, 0, b as isize) };
        });
    }

    fn done(&mut self, r: Result<(), String>) {
        self.busy = false;
        let ok = r.is_ok();
        match r {
            Ok(()) => self.log.push(tr!("Done.").into()),
            Err(e) => {
                for (i, l) in e.lines().enumerate() {
                    self.log.push(if i == 0 { tf!("Failed: {0}", l) } else { format!("  {}", l) });
                }
                message_box(self.hwnd, &e, tr!("Rustify My Windows"), MB_OK | MB_ICONWARNING);
            }
        }
        self.refresh(None);
        // after a change the boxes show the new state
        for r in &mut self.rows {
            r.checked = r.status != Status::NotInstalled;
            for p in &mut r.plugins {
                p.checked = p.status != Status::NotInstalled;
            }
        }
        self.check_online();
        self.invalidate();
        // offer to start what was just installed in place of the running copy
        let relaunch = std::mem::take(&mut self.relaunch);
        if std::mem::take(&mut self.leaving_shell) && ok {
            let ask = tr!("Rusty Explorer is uninstalled, but its taskbar and desktop are still running.\n\nGo back to Windows Explorer now? Your open windows stay open.\n\nOtherwise it comes back at your next sign-in.");
            if message_box(self.hwnd, ask, tr!("Rustify My Windows"), MB_YESNO | MB_ICONQUESTION) == IDYES {
                match ops::back_to_windows_explorer() {
                    Ok(()) => self.log.push(tr!("Started Windows Explorer.").into()),
                    Err(e) => {
                        self.log.push(e.lines().next().unwrap_or_default().to_string());
                        message_box(self.hwnd, &e, tr!("Rustify My Windows"), MB_OK | MB_ICONINFORMATION);
                    }
                }
                self.invalidate();
            }
        }
        if ok {
            for app in relaunch.into_iter().filter(|a| std::path::Path::new(&state::app_exe(a)).exists()) {
                if message_box(self.hwnd, app.relaunch_ask, tr!("Rustify My Windows"), MB_YESNO | MB_ICONQUESTION) == IDYES {
                    match ops::relaunch(app) {
                        Ok(()) => self.log.push(tf!("Started {0}.", app.name)),
                        Err(e) => {
                            self.log.push(e.clone());
                            message_box(self.hwnd, &e, tr!("Rustify My Windows"), MB_OK | MB_ICONINFORMATION);
                        }
                    }
                    self.invalidate();
                }
            }
            // the installer updated itself: go on in the new one
            if state::newer_installer_installed().is_some() && ops::open_installed_installer() {
                unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) };
            }
        }
    }

    fn check_online(&mut self) {
        self.online = Online::Checking;
        let hwnd = self.hwnd;
        std::thread::spawn(move || {
            let r = crate::update::check().map(|_| crate::update::pending());
            let b = Box::into_raw(Box::new(r));
            unsafe { PostMessageW(hwnd, WM_APP_UPDATES, 0, b as isize) };
        });
    }
}

// ---- GDI helpers -----------------------------------------------------------------------------

pub fn fill(dc: HDC, r: &RECT, c: u32) {
    unsafe {
        let b = CreateSolidBrush(c);
        FillRect(dc, r, b);
        DeleteObject(b);
    }
}

pub fn round_rect(dc: HDC, r: &RECT, radius: i32, fill_c: u32, border: u32) {
    unsafe {
        let b = CreateSolidBrush(fill_c);
        let p = CreatePen(PS_SOLID, 1, border);
        let (ob, op) = (SelectObject(dc, b), SelectObject(dc, p));
        RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
        SelectObject(dc, ob);
        SelectObject(dc, op);
        DeleteObject(b);
        DeleteObject(p);
    }
}

/// Draw text; returns the height used (for DT_WORDBREAK, the wrapped height).
pub fn text(dc: HDC, r: &RECT, s: &str, font: HGDIOBJ, color: u32, flags: u32) -> i32 {
    let s = crate::i18n::drawn(s);
    if s.is_empty() {
        return 0; // DrawTextW reads the text even when its length is 0
    }
    let w: Vec<u16> = s.encode_utf16().collect();
    unsafe {
        let old = SelectObject(dc, font);
        SetTextColor(dc, color);
        SetBkMode(dc, TRANSPARENT);
        let mut m = *r;
        DrawTextW(dc, w.as_ptr(), w.len() as i32, &mut m, flags | DT_NOPREFIX | DT_CALCRECT);
        let mut rr = *r;
        DrawTextW(dc, w.as_ptr(), w.len() as i32, &mut rr, flags | DT_NOPREFIX);
        SelectObject(dc, old);
        m.bottom - m.top
    }
}

pub fn measure(dc: HDC, s: &str, font: HGDIOBJ) -> (i32, i32) {
    let s = crate::i18n::drawn(s);
    if s.is_empty() {
        return (0, 0); // DrawTextW reads the text even when its length is 0
    }
    let w: Vec<u16> = s.encode_utf16().collect();
    let mut r = RECT::default();
    unsafe {
        let old = SelectObject(dc, font);
        DrawTextW(dc, w.as_ptr(), w.len() as i32, &mut r, DT_SINGLELINE | DT_NOPREFIX | DT_CALCRECT);
        SelectObject(dc, old);
    }
    (r.right - r.left, r.bottom - r.top)
}

pub fn measure_wrapped(dc: HDC, s: &str, font: HGDIOBJ, width: i32) -> i32 {
    let s = crate::i18n::drawn(s);
    if s.is_empty() {
        return 0; // DrawTextW reads the text even when its length is 0
    }
    let w: Vec<u16> = s.encode_utf16().collect();
    let mut r = RECT::new(0, 0, width.max(1), 0);
    unsafe {
        let old = SelectObject(dc, font);
        DrawTextW(dc, w.as_ptr(), w.len() as i32, &mut r, DT_WORDBREAK | DT_NOPREFIX | DT_CALCRECT);
        SelectObject(dc, old);
    }
    r.bottom - r.top
}

fn set_dark_title(hwnd: HWND, dark: bool) {
    let v: BOOL = dark as BOOL;
    unsafe { DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &v as *const BOOL as *const _, 4) };
}

// ---- window ------------------------------------------------------------------------------------

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(ui) = ui() else { return DefWindowProcW(hwnd, msg, wp, lp) };
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            GetClientRect(hwnd, &mut rc);
            let (w, h) = (rc.right.max(1), rc.bottom.max(1));
            let mem = CreateCompatibleDC(dc);
            let bmp = CreateCompatibleBitmap(dc, w, h);
            let old = SelectObject(mem, bmp);
            ui.paint(mem, w, h);
            BitBlt(dc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
            SelectObject(mem, old);
            DeleteObject(bmp);
            DeleteDC(mem);
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            ui.invalidate();
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
            if ui.dragging {
                ui.drag_to(y);
                return 0;
            }
            let h = ui.hit(x, y);
            if h != ui.hover {
                ui.hover = h;
                ui.invalidate();
            }
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
            0
        }
        WM_MOUSEWHEEL => {
            let notches = (wp >> 16) as u16 as i16 as i32;
            ui.scroll_to(ui.scroll - notches * ui.s(60) / 120);
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
            let mut r = RECT::new(0, 0, 0, 0);
            GetClientRect(hwnd, &mut r);
            if ui.max_scroll > 0 && x >= r.right - ui.s(14) && y < ui.view {
                ui.dragging = true;
                SetCapture(hwnd);
                ui.drag_to(y);
            }
            0
        }
        WM_MOUSELEAVE => {
            if ui.hover.take().is_some() {
                ui.invalidate();
            }
            0
        }
        WM_SETCURSOR if (lp & 0xFFFF) == 1 => {
            let clickable = ui.hover.is_some() && !ui.busy;
            SetCursor(LoadCursorW(0, if clickable { IDC_HAND } else { IDC_ARROW }));
            1
        }
        WM_LBUTTONUP if ui.dragging => {
            ui.dragging = false;
            ReleaseCapture();
            0
        }
        WM_LBUTTONUP => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
            if let Some(h) = ui.hit(x, y) {
                ui.click(h);
            }
            0
        }
        WM_KEYDOWN => {
            match wp {
                VK_RETURN if ui.can_apply() => ui.click(Hit::Apply),
                VK_ESCAPE if !ui.busy => {
                    DestroyWindow(hwnd);
                }
                VK_UP => ui.scroll_to(ui.scroll - ui.s(40)),
                VK_DOWN => ui.scroll_to(ui.scroll + ui.s(40)),
                VK_PRIOR => ui.scroll_to(ui.scroll - ui.view * 9 / 10),
                VK_NEXT => ui.scroll_to(ui.scroll + ui.view * 9 / 10),
                VK_HOME => ui.scroll_to(0),
                VK_END => ui.scroll_to(ui.max_scroll),
                _ => {}
            }
            0
        }
        WM_APP_LOG => {
            let s = Box::from_raw(lp as *mut String);
            ui.log.push(*s);
            ui.invalidate();
            0
        }
        WM_APP_UPDATES => {
            let r = Box::from_raw(lp as *mut Result<Vec<crate::update::Update>, String>);
            ui.online = match *r {
                Ok(u) => Online::Ready(u),
                Err(e) => Online::Failed(e),
            };
            // the versions on GitHub are what this program compares with when it carries no apps
            if catalog::MANAGER_ONLY && !ui.busy {
                ui.refresh(None);
            }
            ui.invalidate();
            0
        }
        WM_APP_DONE => {
            let r = Box::from_raw(lp as *mut Result<(), String>);
            ui.done(*r);
            0
        }
        WM_SETTINGCHANGE => {
            let dark = system_dark();
            if dark != ui.dark {
                ui.dark = dark;
                set_dark_title(hwnd, dark);
                ui.invalidate();
            }
            0
        }
        WM_DPICHANGED => {
            ui.dpi = (wp & 0xFFFF) as u32;
            ui.fonts.delete();
            ui.fonts = Fonts::new(ui.dpi);
            let r = &*(lp as *const RECT);
            SetWindowPos(hwnd, 0, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            ui.invalidate();
            0
        }
        WM_CLOSE => {
            if !ui.busy {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub fn run(uninstall_mode: bool) {
    unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let cls = wz(CLASS);
        let existing = FindWindowW(cls.as_ptr(), std::ptr::null());
        if existing != 0 {
            SetForegroundWindow(existing);
            return;
        }
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: wndproc,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: LoadIconW(inst, 1),
            hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: 0,
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: LoadIconW(inst, 1),
        };
        RegisterClassExW(&wc);

        let dpi = GetDpiForSystem().max(96);
        let mut state = Box::new(Ui {
            hwnd: 0,
            dpi,
            dark: system_dark(),
            fonts: Fonts::new(dpi),
            rows: Vec::new(),
            restore_point: true,
            busy: false,
            scroll: 0,
            max_scroll: 0,
            view: 0,
            dragging: false,
            log: Vec::new(),
            hover: None,
            hits: Vec::new(),
            first_rp: None,
            new_installer: false,
            online: Online::Checking,
            relaunch: Vec::new(),
            leaving_shell: false,
        });
        state.refresh(Some(uninstall_mode));
        UI = Box::into_raw(state);

        let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        // room for the plugin lines; never taller than the screen
        let (w, h) = (720 * dpi as i32 / 96, (900 * dpi as i32 / 96).min(sh - 48 * dpi as i32 / 96));
        let title = if uninstall_mode { tr!("Uninstall Rustify My Windows") } else { tr!("Rustify My Windows") };
        let hwnd = CreateWindowExW(0, cls.as_ptr(), wz(title).as_ptr(), WS_OVERLAPPEDWINDOW & !WS_MAXIMIZEBOX, (sw - w) / 2, (sh - h) / 2, w, h, 0, 0, inst, std::ptr::null_mut());
        if hwnd == 0 {
            return;
        }
        let ui = &mut *UI;
        ui.hwnd = hwnd;
        // the window may be on a monitor with another DPI than the system's
        let real = GetDpiForWindow(hwnd);
        if real != 0 && real != ui.dpi {
            ui.fonts.delete();
            ui.dpi = real;
            ui.fonts = Fonts::new(real);
        }
        set_dark_title(hwnd, ui.dark);
        ui.check_online();
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
