//! The Store page: apps, official plugins, and plugins from repositories the user added, each in a tab of its own
//! (`Cp::store_tab`). Everything that is installed or uninstalled from the Control Panel is asked for here.
use super::pages::{Ctl, Tile};
use super::plugins::{busy, confirm_dll, run, Plug};
use super::updates::{self, Gone, Upd};
use super::{own, Cp, Hot, Page, Pen};
use crate::dialogs::{self, Field};
use crate::plugins::manifest::{Kind, Manifest, SettingType};
use crate::plugins::repos::{self, Offer};
use crate::plugins::{self as engine, store as kept, Plugin};
use crate::sys::*;
use crate::util::*;
use std::collections::BTreeSet;
use std::sync::Mutex;

pub const STORE: &str = "Store";
const GUIDE: &str = "https://github.com/joaquincabrerasimoes/RustifyMyWindows/blob/main/docs/plugins.md#publishing";
const KEY_GUIDE: &str = "https://github.com/joaquincabrerasimoes/RustifyMyWindows/blob/main/docs/plugins.md#private-repositories";

/// The tabs.
const APPS: usize = 0;
const PLUGINS: usize = 1;
const OTHERS: usize = 2;

const EXPLORER: &str = "rusty-explorer";

/// What is marked, by `Pick::key`.
static SELECTED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn selected() -> std::sync::MutexGuard<'static, BTreeSet<String>> {
    SELECTED.lock().unwrap_or_else(|e| e.into_inner())
}

/// `RE_SHOT_MARK=<keys with ;>`: what is marked in the pictures of `--settings-shot`.
pub(super) fn mark_for_shot() {
    selected().extend(std::env::var("RE_SHOT_MARK").unwrap_or_default().split(';').filter(|k| !k.is_empty()).map(str::to_string));
}
pub(super) fn clear_selection() {
    selected().clear();
}

/// Something that can be marked, to install, update or uninstall it.
struct Pick {
    /// "o:<id>" is ours, "r:<repository>:<id>" of a repository, "h:<id>" in the plugins folder and of no repository here.
    key: String,
    id: String,
    repo: String,
    name: String,
    warning: String,
    tab: usize,
    installed: bool,
    update: bool,
}
impl Pick {
    fn can_install(&self) -> bool {
        !self.installed || self.update
    }
    fn gone(&self) -> Option<Gone> {
        let (id, name) = (self.id.clone(), self.name.clone());
        self.installed.then(|| match self.tab {
            APPS => Gone::App(id, name),
            PLUGINS => Gone::Plugin(id, name),
            _ => Gone::Theirs(id, name),
        })
    }
}

/// How an installed plugin can be uninstalled. None: an account, or one that was put beside our exe by hand.
pub(super) fn gone(p: &Plugin) -> Option<Gone> {
    if p.base() != p.m.id {
        return None;
    }
    let (id, name) = (p.m.id.clone(), p.m.name.clone());
    if updates::ready() && updates::packages().iter().any(|x| x.kind == "plugin" && x.id == id && x.installed.is_some()) {
        return Some(Gone::Plugin(id, name));
    }
    p.dir.to_ascii_lowercase().starts_with(&engine::user_dir().to_ascii_lowercase()).then_some(Gone::Theirs(id, name))
}
/// It was installed from this repository.
fn from(p: &Plugin, repo: &str) -> bool {
    repos::source(p).is_some_and(|s| s.eq_ignore_ascii_case(repo))
}
/// Plugins in the user's folder that none of the repositories has: theirs was removed, or they were put there by hand.
fn strays(all: &[repos::Repo]) -> Vec<Plugin> {
    let offered = |p: &Plugin| all.iter().any(|r| from(p, &r.name) && r.offers.iter().any(|o| o.m.id.eq_ignore_ascii_case(&p.m.id)));
    engine::plugins().into_iter().filter(|p| matches!(gone(p), Some(Gone::Theirs(..))) && !offered(p)).collect()
}

fn choices() -> Vec<Pick> {
    let mut out = Vec::new();
    let packages = if updates::ready() { updates::packages() } else { Vec::new() };
    for p in packages {
        let tab = match p.kind.as_str() {
            "app" => APPS,
            "plugin" => PLUGINS,
            _ => continue,
        };
        out.push(Pick { key: format!("o:{}", p.id), installed: p.installed.is_some(), id: p.id, repo: String::new(), name: p.name, warning: p.warning, tab, update: p.update });
    }
    let all = repos::repos();
    for r in &all {
        for o in &r.offers {
            let have = repos::installed(&o.m.id);
            if have.as_ref().is_some_and(|h| !from(h, &r.name)) {
                continue;
            }
            out.push(Pick {
                key: format!("r:{}:{}", r.name, o.m.id),
                id: o.m.id.clone(),
                repo: r.name.clone(),
                name: o.m.name.clone(),
                warning: if o.m.kind == Kind::Dll {
                    tf!("{0} is from {1}, and nobody at Rustify My Windows has checked it. It is a DLL that runs inside Rusty Explorer: it can do anything you can on this PC, and make Rusty Explorer crash or stop responding.", o.m.name, r.name)
                } else {
                    tf!("{0} is from {1}, and nobody at Rustify My Windows has checked it. It is a program: it can do anything you can on this PC.", o.m.name, r.name)
                },
                tab: OTHERS,
                installed: have.is_some(),
                update: have.is_some_and(|h| repos::update_of(&h, std::slice::from_ref(r)).is_some()),
            });
        }
    }
    out.extend(strays(&all).into_iter().map(|p| Pick { key: format!("h:{}", p.m.id), id: p.m.id, repo: String::new(), name: p.m.name, warning: String::new(), tab: OTHERS, installed: true, update: false }));
    out
}

fn has_explorer() -> bool {
    updates::packages().iter().any(|a| a.id == EXPLORER && a.installed.is_some())
}
fn toggle(key: &str) {
    let list = choices();
    let Some(p) = list.iter().find(|p| p.key == key) else { return };
    let explorer = has_explorer();
    let mut set = selected();
    if set.remove(key) {
        if p.id == EXPLORER && !explorer {
            // its plugins need it
            set.retain(|k| !list.iter().any(|x| x.key == *k && x.tab == PLUGINS));
        }
    } else {
        if p.tab == PLUGINS && !explorer {
            set.insert(format!("o:{EXPLORER}"));
        }
        set.insert(key.to_string());
    }
}

/// How a thing of the store is now, for its tile.
#[derive(Clone, Copy, PartialEq)]
enum Now {
    Absent,
    Here,
    Older,
}
/// What can be done with one, and the button to its guide on GitHub.
fn buttons(now: Now, key: &str, get: Option<Hot>, guide: Option<String>, locked: bool) -> Vec<(String, Hot, bool)> {
    let mut v = vec![];
    if !locked {
        if let Some(h) = get.filter(|_| now != Now::Here) {
            v.push((if now == Now::Older { tr!("Update") } else { tr!("Install") }.to_string(), h, true));
        }
        if now != Now::Absent {
            v.push((tr!("Uninstall").to_string(), Hot::Plug(Plug::Uninstall(key.to_string())), false));
        }
    }
    if let Some(url) = guide {
        v.push((tr!("Read the guide").to_string(), Hot::Plug(Plug::Learn(url)), false));
    }
    v
}
fn badge(now: Now) -> Option<(String, bool)> {
    match now {
        Now::Absent => None,
        Now::Here => Some((tr!("Installed").to_string(), false)),
        Now::Older => Some((tr!("Update").to_string(), true)),
    }
}
/// "1.0  \u{2192}  1.1", with what else there is to say.
fn about(have: Option<&str>, latest: &str, now: Now, more: &[&str]) -> String {
    let mut t = match have {
        Some(h) if now == Now::Older => format!("{h}  \u{2192}  {latest}"),
        Some(h) => h.to_string(),
        None => latest.to_string(),
    };
    for m in more.iter().filter(|m| !m.is_empty()) {
        t.push_str(&format!("  \u{b7}  {m}"));
    }
    t
}

/// Without a question: programs, and the DLLs that already were one.
fn quiet(list: Vec<(Plugin, Offer)>) -> Vec<Offer> {
    list.into_iter().filter(|(p, o)| o.m.kind == Kind::Exe || p.m.kind == Kind::Dll).map(|x| x.1).collect()
}

pub(super) fn opened(page: &Page) {
    if *page == own::page(STORE) || (*page == own::page(own::PLUGINS) || *page == own::page(updates::UPDATES)) && updates::looks() {
        repos::look(false);
    }
}

impl Cp {
    pub(super) fn draw_store(&self, p: &mut Pen) {
        let hot = Hot::Plug;
        let locked = updates::working();
        let list = choices();
        let set = selected().clone();
        let packages = updates::packages();
        let tab = self.store_tab.min(OTHERS);
        let waiting = |t: usize| list.iter().filter(|x| x.tab == t && x.update).count();
        p.tabs(&[(tr!("Apps").to_string(), waiting(APPS), hot(Plug::Tab(APPS))), (tr!("Plugins").to_string(), waiting(PLUGINS), hot(Plug::Tab(PLUGINS))), (tr!("From other repositories").to_string(), waiting(OTHERS), hot(Plug::Tab(OTHERS)))], tab);
        p.para(
            match tab {
                APPS => tr!("Our programs, which stand in for the ones of Windows. Each works by itself."),
                PLUGINS => tr!("Our additions to Rusty Explorer: cloud drives, calendars, your devices and more."),
                _ => tr!("Plugins other people publish on GitHub, and your own. Nobody at Rustify My Windows checks them: add only repositories of people you trust."),
            },
            p.t.dim,
        );
        let look = if repos::looking() || updates::looking() { tr!("Looking for updates…") } else { tr!("Look for updates") };
        let mut links = vec![];
        if tab == OTHERS {
            links.push((tr!("Add a repository").to_string(), hot(Plug::AddRepo)));
        }
        links.push((look.to_string(), hot(Plug::Look)));
        if !locked && (waiting(APPS) + waiting(PLUGINS) + waiting(OTHERS)) > 1 {
            links.push((tr!("Update all").to_string(), Hot::Upd(Upd::Update("all".into()))));
        }
        if !locked && list.iter().any(|x| x.tab == tab && x.can_install() && !set.contains(&x.key)) {
            links.push((tr!("Mark all you can install").to_string(), hot(Plug::SelectAll)));
        }
        match tab {
            PLUGINS => links.push((tr!("Settings of the plugins").to_string(), Hot::Nav(own::page(own::PLUGINS)))),
            OTHERS => {
                links.push((tr!("Get a key for a private one").to_string(), hot(Plug::KeyGuide)));
                links.push((tr!("Publish your own").to_string(), hot(Plug::Guide)));
            }
            _ => {}
        }
        p.links_flow(&links, p.f.ui);
        updates::draw_progress(p);
        if let Some((_, what)) = busy() {
            p.para(&format!("{what}\u{2026}"), p.t.accent);
        }
        let mark = |key: &str| (!locked && list.iter().any(|x| x.key == key)).then(|| (hot(Plug::Select(key.to_string())), set.contains(key)));
        if tab == OTHERS {
            self.draw_others(p, locked, &mark);
        } else if !updates::ready() {
            p.para(tr!("These are installed by Rustify My Windows, which isn't on this PC yet, or is an older one. Download the newest and run it once."), p.t.dim);
            p.links_flow(&[(tr!("Go to the download").to_string(), Hot::Upd(Upd::Releases))], p.f.ui);
        } else {
            let kind = if tab == APPS { "app" } else { "plugin" };
            let now = |x: &updates::Package| if x.update { Now::Older } else if x.installed.is_some() { Now::Here } else { Now::Absent };
            let explorer = has_explorer();
            for (title, what) in [(tr!("Updates"), Now::Older), (if tab == APPS { tr!("Apps you can install") } else { tr!("Plugins you can install") }, Now::Absent), (tr!("Installed"), Now::Here)] {
                let here: Vec<&updates::Package> = packages.iter().filter(|x| x.kind == kind && now(x) == what).collect();
                if here.is_empty() {
                    continue;
                }
                p.section(title);
                let tiles = here
                    .iter()
                    .map(|x| {
                        let key = format!("o:{}", x.id);
                        // (marked together with Rusty Explorer it can)
                        let alone = tab == APPS || explorer;
                        let get = if x.update { Upd::Update(x.id.clone()) } else { Upd::Install(x.id.clone()) };
                        Tile {
                            name: x.name.clone(),
                            about: about(x.installed.as_deref(), &x.latest, what, &[]),
                            about_color: if x.update { p.t.accent } else { p.t.dim },
                            text: x.summary.clone(),
                            badge: if !alone && what == Now::Absent { Some((tr!("Needs Rusty Explorer").to_string(), false)) } else { badge(what) },
                            buttons: buttons(what, &key, alone.then_some(Hot::Upd(get)), super::guide::official(&x.id), locked),
                            mark: mark(&key),
                        }
                    })
                    .collect();
                p.tiles(tiles, &|p, i, r| {
                    let x = here[i];
                    if !super::guide::draw_thumb(p.dc, &x.id, r) {
                        let icon = updates::icon_of(x).and_then(|f| super::plugins::exe_icon(&f, x.installed.as_deref().unwrap_or(""), p.s(48)));
                        p.no_picture(&r, icon, if tab == APPS { '\u{E71D}' } else { '\u{EA86}' });
                    }
                });
            }
            if packages.is_empty() {
                p.para(tr!("Looking for updates…"), p.t.dim);
            }
        }
        let marked: Vec<&Pick> = list.iter().filter(|x| set.contains(&x.key)).collect();
        if !locked && !marked.is_empty() {
            let (get, away) = (marked.iter().filter(|x| x.can_install()).count(), marked.iter().filter(|x| x.installed).count());
            let mut b = vec![];
            if get > 0 {
                b.push((if marked.iter().any(|x| x.update) { tf!("Install or update ({0})", get) } else { tf!("Install ({0})", get) }, hot(Plug::InstallSelected), true));
            }
            if away > 0 {
                b.push((tf!("Uninstall ({0})", away), hot(Plug::UninstallSelected), false));
            }
            b.push((tr!("Unmark all").to_string(), hot(Plug::ClearSelection), false));
            p.bottom_bar(&tf!("Marked: {0}", marked.len()), &b);
        }
    }

    /// The tab of the repositories the user added.
    fn draw_others(&self, p: &mut Pen, locked: bool, mark: &dyn Fn(&str) -> Option<(Hot, bool)>) {
        let hot = Hot::Plug;
        let all = repos::repos();
        if all.is_empty() {
            p.para(tr!("No repositories yet. Add one with its address on GitHub; a private one also needs a key that you make there."), p.t.text);
        }
        let dll = |m: &Manifest| if m.kind == Kind::Dll { tr!("DLL, runs inside Rusty Explorer") } else { "" };
        for r in &all {
            let private = repos::has_key(&r.name);
            p.section(&r.name);
            if private {
                p.para(tr!("Private: it is read with the key you gave. The key is kept encrypted on this PC and only sent to GitHub."), p.t.dim);
            }
            if !r.error.is_empty() {
                p.para(&r.error, p.t.warn);
            }
            let mut links = vec![(tr!("Open on GitHub").to_string(), hot(Plug::RepoPage(r.name.clone())))];
            if !locked {
                links.push((if private { tr!("Change the key") } else { tr!("Add a key") }.to_string(), hot(Plug::RepoKey(r.name.clone()))));
                links.push((tr!("Remove this repository").to_string(), hot(Plug::RemoveRepo(r.name.clone()))));
            }
            p.links_flow(&links, p.f.ui);
            if r.offers.is_empty() {
                p.para(if repos::looking() { tr!("Looking for updates…") } else { tr!("No plugins to install.") }, p.t.dim);
                continue;
            }
            let have: Vec<Option<Plugin>> = r.offers.iter().map(|o| repos::installed(&o.m.id)).collect();
            let tiles = r
                .offers
                .iter()
                .zip(&have)
                .map(|(o, h)| {
                    let key = format!("r:{}:{}", r.name, o.m.id);
                    let ours = h.as_ref().filter(|h| from(h, &r.name));
                    let now = match ours {
                        Some(h) if repos::update_of(h, std::slice::from_ref(r)).is_some() => Now::Older,
                        Some(_) => Now::Here,
                        None => Now::Absent,
                    };
                    // another one has its id
                    let taken = h.is_some() && ours.is_none();
                    let size = format!("{:.1} MB", o.size() as f64 / 1048576.0);
                    Tile {
                        name: o.m.name.clone(),
                        about: about(ours.map(|h| h.m.version.as_str()), &o.m.version, now, &[dll(&o.m), &o.m.author, if now == Now::Here { "" } else { &size }]),
                        about_color: if o.m.kind == Kind::Dll { p.t.warn } else if now == Now::Older { p.t.accent } else { p.t.dim },
                        text: if taken { tr!("Another plugin with the same id is installed").to_string() } else { o.m.description.clone() },
                        badge: badge(now),
                        buttons: buttons(now, &key, (!taken).then(|| hot(Plug::Get(r.name.clone(), o.m.id.clone()))), super::guide::repository(&o.m.guide, &r.name), locked),
                        mark: mark(&key),
                    }
                })
                .collect();
            p.tiles(tiles, &|p, i, at| {
                let icon = have[i].as_ref().filter(|h| from(h, &r.name)).and_then(|h| super::plugins::exe_icon(&join_path(&h.dir, &h.m.entry), &h.m.version, p.s(48)));
                p.no_picture(&at, icon, r.offers[i].m.glyph);
            });
        }
        let left = strays(&all);
        if !left.is_empty() {
            p.section(tr!("Without a repository"));
            p.para(tr!("Installed from a repository that isn't here any more, or put in the plugins folder by hand. They get no updates."), p.t.dim);
            let tiles = left
                .iter()
                .map(|h| {
                    let key = format!("h:{}", h.m.id);
                    let guide = repos::source(h).and_then(|r| super::guide::repository(&h.m.guide, &r));
                    Tile { name: h.m.name.clone(), about: about(None, &h.m.version, Now::Here, &[dll(&h.m), &h.m.author]), about_color: if h.m.kind == Kind::Dll { p.t.warn } else { p.t.dim }, text: h.m.description.clone(), badge: badge(Now::Here), buttons: buttons(Now::Here, &key, None, guide, locked), mark: mark(&key) }
                })
                .collect();
            p.tiles(tiles, &|p, i, at| p.no_picture(&at, super::plugins::exe_icon(&join_path(&left[i].dir, &left[i].m.entry), &left[i].m.version, p.s(48)), left[i].m.glyph));
        }
    }

    /// Ask, with the choice to keep or delete what they keep for the user, and do it.
    pub(super) fn uninstall(&mut self, list: Vec<Gone>) {
        let hwnd = self.hwnd;
        if list.is_empty() || updates::working() {
            return;
        }
        let explorer = list.iter().any(|g| g.id() == EXPLORER);
        let mut text = match list.as_slice() {
            [one] => tf!("Uninstall {0}?", one.name()),
            v => tf!("Uninstall these?\n\n{0}", v.iter().map(|g| g.name()).collect::<Vec<_>>().join("\n")),
        };
        let mut say = |t: &str| {
            text.push_str("\n\n");
            text.push_str(t);
        };
        if explorer {
            say(tr!("Rusty Explorer takes all of its plugins with it. The taskbar and desktop keep running until you sign out; then Windows Explorer comes back."));
        }
        // files that are only online can't be opened without what fetches them
        for p in engine::plugins().iter().filter(|p| explorer || list.iter().any(|g| !g.is_app() && g.id() == p.base())) {
            for f in p.m.settings.iter().filter(|s| s.ty == SettingType::Folder).map(|s| kept::value(&p.m.id, &s.key)).filter(|f| !f.is_empty()) {
                say(&tf!("The files stay in {0}, but it isn't synced any more, and online-only files there can't be opened. If you need them on this PC, choose “Always keep on this device” for them first and wait until they are downloaded.", f));
            }
        }
        let fields = vec![
            Field::choice(tr!("Settings and data"), vec![tr!("Keep them, for the next time it is installed").to_string(), tr!("Delete them from this PC").to_string()], 0),
            Field::Note(tr!("That is the settings, accounts and sign-ins, and everything else it keeps for itself. Your own files, and what is in your online accounts, always stay.").into()),
        ];
        let Some(v) = dialogs::form(hwnd, tr!("Uninstall"), &text, fields, tr!("Uninstall")) else { return };
        let wipe = v[0].index() == 1;
        if wipe {
            let open = updates::still_open(&list);
            if !open.is_empty() {
                message_box(hwnd, &tf!("Close these first, or they write their settings again when they end: {0}.", open.join(", ")), tr!("Uninstall"), MB_ICONINFORMATION);
                return;
            }
            if explorer && message_box(hwnd, tr!("This deletes everything Rusty Explorer keeps for you, at your next sign-in: its settings and pins, the events of the calendars that are only on this PC, and the settings and sign-ins of all plugins. It can't be undone.\n\nDelete it?"), tr!("Uninstall"), MB_YESNO | MB_ICONWARNING) != IDYES {
                return;
            }
        }
        let what = match list.as_slice() {
            [one] => tf!("Uninstalling {0}", one.name()),
            v => tf!("Uninstalling {0} apps and plugins", v.len()),
        };
        updates::uninstall(what, list, wipe);
        invalidate(hwnd);
    }

    /// The address and key of a repository, until both can be right. `repo`: only its key is asked for.
    fn ask_repo(&self, repo: Option<&str>) -> Option<(String, String)> {
        let hwnd = self.hwnd;
        let title = if repo.is_some() { tr!("Key of the repository") } else { tr!("Add a repository") };
        let (mut address, mut key) = (repo.unwrap_or("").to_string(), String::new());
        loop {
            let mut fields = vec![];
            if repo.is_none() {
                fields.push(Field::text(tr!("Address on GitHub"), &address));
                fields.push(Field::Note(tr!("For example https://github.com/owner/name, or owner/name.").into()));
            }
            fields.push(Field::password(tr!("Key, only for a private repository"), &key));
            fields.push(Field::Note(tr!("You make it on GitHub: Settings > Developer settings > Personal access tokens > Fine-grained tokens. Choose only this repository, and the permission Contents: Read-only. It is kept encrypted on this PC and only sent to GitHub.").into()));
            let intro = match repo {
                Some(r) => tf!("A new key for {0}. Leave it empty if the repository is public now.", r),
                None => tr!("Its plugins show up in the store, and the ones you install get their updates from it.").to_string(),
            };
            let v = dialogs::form(hwnd, title, &intro, fields, if repo.is_some() { tr!("Save") } else { tr!("Add") })?;
            if repo.is_none() {
                address = v[0].text();
            }
            key = v[v.len() - 2].text().trim().to_string();
            let wrong = match repos::parse_repo(&address) {
                None => tr!("That isn't the address of a GitHub repository.").to_string(),
                Some(r) if r.eq_ignore_ascii_case(repos::OFFICIAL) => tr!("The plugins of Rustify My Windows are always in the store.").into(),
                Some(r) if repo.is_none() && repos::repos().iter().any(|x| x.name.eq_ignore_ascii_case(&r)) => tf!("{0} is already in the store.", r),
                Some(_) if !key.is_empty() && repos::parse_key(&key).is_none() => tr!("That isn't a key of GitHub. They start with github_pat_ or ghp_ and have only letters, digits and _.").into(),
                Some(r) => return Some((r, key)),
            };
            message_box(hwnd, &wrong, title, MB_ICONWARNING);
        }
    }

    /// The rows of the Updates page for plugins of repositories.
    pub(super) fn draw_store_updates(&self, p: &mut Pen, list: &[(Plugin, Offer)]) {
        if list.is_empty() {
            return;
        }
        p.section(tr!("Plugins from your repositories"));
        let busy = busy();
        for (h, o) in list {
            let m = Manifest { version: format!("{}  \u{2192}  {}", h.m.version, o.m.version), ..o.m.clone() };
            let status = busy.as_ref().filter(|b| b.0 == o.m.id).map_or(tf!("From {0}", o.repo), |b| format!("{}\u{2026}", b.1));
            let ctl = if busy.is_some() || updates::working() { Ctl::None } else { Ctl::Button(tr!("Update").into()) };
            p.plugin(&m, &h.dir, &status, ctl, Plug::Get(o.repo.clone(), o.m.id.clone()), &[]);
        }
    }

    pub(super) fn store_act(&mut self, a: Plug) {
        let hwnd = self.hwnd;
        match a {
            // (an install that runs has its own list by now)
            Plug::Select(_) | Plug::SelectAll | Plug::ClearSelection | Plug::InstallSelected | Plug::UninstallSelected if updates::working() => {}
            Plug::Tab(t) => {
                self.store_tab = t;
                self.scroll.pos = 0;
            }
            Plug::Uninstall(key) => self.uninstall(choices().iter().filter(|p| p.key == key).filter_map(Pick::gone).collect()),
            Plug::UninstallSelected => {
                let set = selected().clone();
                self.uninstall(choices().iter().filter(|p| set.contains(&p.key)).filter_map(Pick::gone).collect());
            }
            Plug::KeyGuide => {
                shell_exec(hwnd, KEY_GUIDE, "", None, None);
            }
            Plug::RepoKey(r) => {
                if let Some((repo, key)) = self.ask_repo(Some(&r)) {
                    run(hwnd, "", tf!("Reading {0}", repo), move || repos::add(&repo, &key).map(|_| String::new()));
                }
            }
            Plug::Select(key) => toggle(&key),
            Plug::SelectAll => {
                let tab = self.store_tab;
                let all: Vec<Pick> = choices().into_iter().filter(|p| p.tab == tab && p.can_install()).collect();
                if tab == PLUGINS && !all.is_empty() && !has_explorer() {
                    selected().insert(format!("o:{EXPLORER}"));
                }
                selected().extend(all.into_iter().map(|p| p.key));
            }
            Plug::ClearSelection => clear_selection(),
            Plug::InstallSelected => {
                let set = selected().clone();
                let list: Vec<Pick> = choices().into_iter().filter(|p| set.contains(&p.key) && p.can_install()).collect();
                if list.is_empty() {
                    return;
                }
                let mut ask = tf!("Install these?\n\n{0}", list.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join("\n"));
                for p in list.iter().filter(|p| !p.warning.is_empty()) {
                    // (the ones of repositories have their name in it)
                    ask.push_str(&if p.tab == OTHERS { format!("\n\n{}", p.warning) } else { format!("\n\n{}: {}", p.name, p.warning) });
                }
                if list.iter().any(|p| p.id == EXPLORER && p.update) {
                    ask.push_str("\n\n");
                    ask.push_str(tr!("The taskbar and desktop keep running. Restart Rusty Explorer afterwards to use its new version."));
                }
                if message_box(hwnd, &ask, tr!("Store"), MB_YESNO | MB_ICONQUESTION) != IDYES {
                    return;
                }
                // one run of the installer for all of ours: one administrator prompt, one restore point
                let ids = |tab: usize, update: bool| list.iter().filter(|p| p.tab != OTHERS && p.update == update && (update || p.tab == tab)).map(|p| p.id.as_str()).collect::<Vec<_>>().join(",");
                let args = [("update", ids(APPS, true)), ("install", ids(APPS, false)), ("plugins+", ids(PLUGINS, false))].into_iter().filter(|a| !a.1.is_empty()).map(|(k, v)| format!("{k}={v}")).collect();
                let theirs = list.iter().filter(|p| p.tab == OTHERS).map(|p| (p.repo.clone(), p.id.clone(), p.name.clone())).collect();
                let what = match list.as_slice() {
                    [one] => tf!("Installing {0}", one.name),
                    v => tf!("Installing {0} apps and plugins", v.len()),
                };
                updates::store_change(what, args, theirs);
            }
            Plug::Look => {
                updates::look_now();
                repos::look(true);
            }
            Plug::Guide => {
                shell_exec(hwnd, GUIDE, "", None, None);
            }
            Plug::RepoPage(r) => {
                shell_exec(hwnd, &format!("https://github.com/{r}"), "", None, None);
            }
            Plug::RemoveRepo(r) => {
                if dialogs::confirm(hwnd, tr!("Store"), &tf!("Remove {0} from the store? Its plugins that are installed stay, but don't get updates any more.", r)) {
                    repos::forget(&r);
                }
            }
            Plug::AddRepo => {
                let Some((repo, key)) = self.ask_repo(None) else { return };
                let ask = tf!("Nobody checks the plugins of {0}. A plugin is a program: it can do anything you can on this PC, such as reading your files.\n\nOnly add repositories of people you trust. Add it?", repo);
                if message_box(hwnd, &ask, tr!("Add a repository"), MB_YESNO | MB_ICONWARNING) == IDYES {
                    self.navigate(own::page(STORE), true);
                    self.store_tab = OTHERS;
                    run(hwnd, "", tf!("Adding {0}", repo), move || repos::add(&repo, &key).map(|_| String::new()));
                }
            }
            Plug::Get(repo, id) => {
                if updates::working() {
                    return;
                }
                let Some(o) = repos::repos().into_iter().find(|r| r.name == repo).and_then(|r| r.offers.into_iter().find(|o| o.m.id == id)) else { return };
                let have = repos::installed(&id);
                if have.is_none() {
                    let ask = tf!("Install {0} from {1}?\n\nIt is a program: it can do anything you can on this PC, and nobody at Rustify My Windows has checked it. It is turned on right away.", o.m.name, repo);
                    if message_box(hwnd, &ask, tr!("Store"), MB_YESNO | MB_ICONQUESTION) != IDYES {
                        return;
                    }
                }
                if o.m.kind == Kind::Dll && have.as_ref().is_none_or(|h| h.m.kind == Kind::Exe) && !confirm_dll(hwnd, &o.m.name) {
                    return;
                }
                let what = if have.is_some() { tf!("Updating {0}", o.m.name) } else { tf!("Installing {0}", o.m.name) };
                run(hwnd, &id.clone(), what, move || repos::install(&repo, &id).map(|_| String::new()));
            }
            Plug::GetAll => {
                if updates::working() {
                    return;
                }
                let list = quiet(repos::updates());
                if list.is_empty() {
                    return;
                }
                run(hwnd, "", tr!("Updating the plugins from your repositories").into(), move || {
                    let wrong: Vec<String> = list.iter().filter_map(|o| repos::install(&o.repo, &o.m.id).err().map(|e| format!("{}: {e}", o.m.name))).collect();
                    if wrong.is_empty() { Ok(String::new()) } else { Err(wrong.join("\n")) }
                });
            }
            _ => {}
        }
        invalidate(hwnd);
    }
}
