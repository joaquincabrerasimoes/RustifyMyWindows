//! The Store page: apps, official plugins, and plugins from repositories the user added.
use super::pages::Ctl;
use super::plugins::{busy, confirm_dll, run, Plug};
use super::updates::{self, Upd};
use super::{own, Cp, Hot, Page, Pen};
use crate::dialogs::{self, Field};
use crate::plugins::manifest::{Kind, Manifest};
use crate::plugins::repos::{self, Offer};
use crate::plugins::Plugin;
use crate::gfx;
use crate::sys::*;
use crate::util::*;
use std::collections::BTreeSet;
use std::sync::Mutex;

pub const STORE: &str = "Store";
const GUIDE: &str = "https://github.com/joaquincabrerasimoes/RustifyMyWindows/blob/main/docs/plugins.md#publishing";

const EXPLORER: &str = "rusty-explorer";

/// What is marked, by `Pick::key`.
static SELECTED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn selected() -> std::sync::MutexGuard<'static, BTreeSet<String>> {
    SELECTED.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn clear_selection() {
    selected().clear();
}

/// Something that can be marked: not installed, or with an update.
struct Pick {
    /// "o:<id>" is ours, "r:<repository>:<id>" of a repository.
    key: String,
    id: String,
    repo: String,
    name: String,
    warning: String,
    kind: String,
    update: bool,
}

fn choices() -> Vec<Pick> {
    let mut out = Vec::new();
    let packages = if updates::ready() { updates::packages() } else { Vec::new() };
    for p in &packages {
        if p.kind != "app" && p.kind != "plugin" || p.installed.is_some() && !p.update {
            continue;
        }
        out.push(Pick { key: format!("o:{}", p.id), id: p.id.clone(), repo: String::new(), name: p.name.clone(), warning: p.warning.clone(), kind: p.kind.clone(), update: p.update });
    }
    for r in repos::repos() {
        for o in &r.offers {
            let have = repos::installed(&o.m.id);
            let ours = have.as_ref().is_some_and(|h| repos::source(h).is_some_and(|s| s.eq_ignore_ascii_case(&r.name)));
            if have.is_some() && (!ours || have.as_ref().is_none_or(|h| repos::update_of(h, std::slice::from_ref(&r)).is_none())) {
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
                kind: "repo".into(),
                update: have.is_some(),
            });
        }
    }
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
            set.retain(|k| !list.iter().any(|x| x.key == *k && x.kind == "plugin"));
        }
    } else {
        if p.kind == "plugin" && !explorer {
            set.insert(format!("o:{EXPLORER}"));
        }
        set.insert(key.to_string());
    }
}

/// The buttons for what is marked.
fn controls(p: &mut Pen, list: &[Pick], set: &BTreeSet<String>, locked: bool) {
    if locked || list.is_empty() {
        return;
    }
    let n = list.iter().filter(|x| set.contains(&x.key)).count();
    let mut links = vec![];
    if n > 0 {
        links.push((tn!(n, "Install the one that is marked", "Install the {0} that are marked", n), Hot::Plug(Plug::InstallSelected)));
        links.push((tr!("Unmark all").to_string(), Hot::Plug(Plug::ClearSelection)));
    }
    if n < list.len() {
        links.push((tr!("Mark all").to_string(), Hot::Plug(Plug::SelectAll)));
    }
    p.links_flow(&links, p.f.ui);
}
/// A row with a box to mark it, when it can be installed; the whole row marks it, except its button.
fn row(p: &mut Pen, list: &[Pick], set: &BTreeSet<String>, locked: bool, key: &str, draw: impl FnOnce(&mut Pen)) {
    let (x, w, top, before) = (p.x, p.w, p.y, p.hots.len());
    let left = p.s(36);
    p.x += left;
    p.w -= left;
    draw(p);
    (p.x, p.w) = (x, w);
    if locked || p.y < p.clip.top || top > p.clip.bottom || !list.iter().any(|i| i.key == key) {
        return;
    }
    let hot = Hot::Plug(Plug::Select(key.to_string()));
    let at = gfx::rc(x, top, x + left, p.y);
    let on = set.contains(key);
    gfx::glyph(p.dc, p.f.icon, gfx::g::CHECKBOX, &at, if on || p.hover.as_ref() == Some(&hot) { p.t.accent } else { p.t.dim });
    if on {
        gfx::glyph(p.dc, p.f.icon_sm, gfx::g::CHECK, &at, p.t.accent);
    }
    // under the button of the row, which was drawn before
    p.hots.insert(before, (gfx::rc(x, top, x + w, p.y), hot));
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
        p.para(tr!("Our apps and plugins, and the plugins of the GitHub repositories you add. Mark several to install them at once."), p.t.dim);
        let look = if repos::looking() || updates::looking() { tr!("Looking for updates…") } else { tr!("Look again") };
        p.links_flow(&[(tr!("Add a repository").to_string(), hot(Plug::AddRepo)), (look.to_string(), hot(Plug::Look)), (tr!("Installed plugins").to_string(), Hot::Nav(own::page(own::PLUGINS))), (tr!("Publish your own").to_string(), hot(Plug::Guide))], p.f.ui);
        let locked = updates::working();
        let list = choices();
        let set = selected().clone();
        updates::draw_progress(p);
        if let Some((_, what)) = busy() {
            p.para(&format!("{what}\u{2026}"), p.t.accent);
        }
        controls(p, &list, &set, locked);
        let packages = updates::packages();
        if !updates::ready() {
            p.section(tr!("Apps"));
            p.para(tr!("These are installed by Rustify My Windows, which isn't on this PC yet, or is an older one. Download the newest and run it once."), p.t.dim);
            p.links_flow(&[(tr!("Go to the download").to_string(), Hot::Upd(Upd::Releases))], p.f.ui);
        } else if packages.is_empty() {
            p.para(tr!("Looking for updates…"), p.t.dim);
        }
        let explorer = packages.iter().any(|x| x.id == EXPLORER && x.installed.is_some());
        for (kind, title) in [("app", tr!("Apps")), ("plugin", tr!("Plugins"))] {
            if !updates::ready() || !packages.iter().any(|x| x.kind == kind) {
                continue;
            }
            p.section(title);
            for x in packages.iter().filter(|x| x.kind == kind) {
                let alone = kind == "app" || explorer;
                let ctl = match () {
                    _ if locked => Ctl::None,
                    _ if x.update => Ctl::Button(tr!("Update").into()),
                    _ if x.installed.is_some() => Ctl::Text(tr!("Installed").into()),
                    _ if alone => Ctl::Button(tr!("Install").into()),
                    _ => Ctl::Text(tr!("Needs Rusty Explorer").into()),
                };
                let act = if x.update { Upd::Update(x.id.clone()) } else { Upd::Install(x.id.clone()) };
                row(p, &list, &set, locked, &format!("o:{}", x.id), |p| p.package(x, ctl, act));
            }
        }
        for r in repos::repos() {
            p.section(&r.name);
            if !r.error.is_empty() {
                p.para(&r.error, p.t.warn);
            }
            if r.offers.is_empty() {
                p.para(if repos::looking() { tr!("Looking for updates…") } else { tr!("No plugins to install.") }, p.t.dim);
            }
            for o in &r.offers {
                let have = repos::installed(&o.m.id);
                let ours = have.as_ref().is_some_and(|h| repos::source(h).is_some_and(|s| s.eq_ignore_ascii_case(&r.name)));
                let newer = have.as_ref().filter(|_| ours).and_then(|h| repos::update_of(h, std::slice::from_ref(&r)));
                let ctl = match &have {
                    _ if locked => Ctl::None,
                    None => Ctl::Button(tr!("Install").into()),
                    Some(_) if newer.is_some() => Ctl::Button(tr!("Update").into()),
                    Some(_) => Ctl::None,
                };
                let status = match &have {
                    None => format!("{:.1} MB", o.size() as f64 / 1048576.0),
                    Some(h) if newer.is_some() => tf!("Version {0} is installed", h.m.version),
                    Some(_) if ours => tr!("Installed").into(),
                    Some(_) => tr!("Another plugin with the same id is installed").into(),
                };
                let dir = have.as_ref().filter(|_| ours).map_or("", |h| h.dir.as_str());
                row(p, &list, &set, locked, &format!("r:{}:{}", r.name, o.m.id), |p| p.plugin(&o.m, dir, &status, ctl, Plug::Get(r.name.clone(), o.m.id.clone()), &[]));
            }
            p.gap(6);
            p.links_flow(&[(tr!("Open on GitHub").to_string(), hot(Plug::RepoPage(r.name.clone()))), (tr!("Remove this repository").to_string(), hot(Plug::RemoveRepo(r.name.clone())))], p.f.ui);
        }
        p.gap(6);
        controls(p, &list, &set, locked);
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
            Plug::Select(_) | Plug::SelectAll | Plug::ClearSelection | Plug::InstallSelected if updates::working() => {}
            Plug::Select(key) => toggle(&key),
            Plug::SelectAll => *selected() = choices().into_iter().map(|p| p.key).collect(),
            Plug::ClearSelection => clear_selection(),
            Plug::InstallSelected => {
                let set = selected().clone();
                let list: Vec<Pick> = choices().into_iter().filter(|p| set.contains(&p.key)).collect();
                if list.is_empty() {
                    return;
                }
                let mut ask = tf!("Install these?\n\n{0}", list.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join("\n"));
                for p in list.iter().filter(|p| !p.warning.is_empty()) {
                    // (the ones of repositories have their name in it)
                    ask.push_str(&if p.kind == "repo" { format!("\n\n{}", p.warning) } else { format!("\n\n{}: {}", p.name, p.warning) });
                }
                if list.iter().any(|p| p.id == EXPLORER && p.update) {
                    ask.push_str("\n\n");
                    ask.push_str(tr!("The taskbar and desktop keep running. Restart Rusty Explorer afterwards to use its new version."));
                }
                if message_box(hwnd, &ask, tr!("Store"), MB_YESNO | MB_ICONQUESTION) != IDYES {
                    return;
                }
                // one run of the installer for all of ours: one administrator prompt, one restore point
                let ids = |kind: &str, update: bool| list.iter().filter(|p| p.kind != "repo" && p.update == update && (update || p.kind == kind)).map(|p| p.id.as_str()).collect::<Vec<_>>().join(",");
                let args = [("update", ids("", true)), ("install", ids("app", false)), ("plugins+", ids("plugin", false))].into_iter().filter(|a| !a.1.is_empty()).map(|(k, v)| format!("{k}={v}")).collect();
                let theirs = list.iter().filter(|p| p.kind == "repo").map(|p| (p.repo.clone(), p.id.clone(), p.name.clone())).collect();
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
                let mut value = String::new();
                let repo = loop {
                    let fields = vec![Field::text(tr!("Address on GitHub"), &value), Field::Note(tr!("For example https://github.com/owner/name, or owner/name.").into())];
                    let Some(v) = dialogs::form(hwnd, tr!("Add a repository"), tr!("Its plugins show up in the store, and the ones you install get their updates from it."), fields, tr!("Add")) else { return };
                    value = v[0].text();
                    let text = match repos::parse_repo(&value) {
                        None => tr!("That isn't the address of a GitHub repository.").to_string(),
                        Some(r) if r.eq_ignore_ascii_case(repos::OFFICIAL) => tr!("The plugins of Rustify My Windows are always in the store.").into(),
                        Some(r) if repos::repos().iter().any(|x| x.name.eq_ignore_ascii_case(&r)) => tf!("{0} is already in the store.", r),
                        Some(r) => break r,
                    };
                    message_box(hwnd, &text, tr!("Add a repository"), MB_ICONWARNING);
                };
                let ask = tf!("Nobody checks the plugins of {0}. A plugin is a program: it can do anything you can on this PC, such as reading your files.\n\nOnly add repositories of people you trust. Add it?", repo);
                if message_box(hwnd, &ask, tr!("Add a repository"), MB_YESNO | MB_ICONWARNING) == IDYES {
                    self.navigate(own::page(STORE), true);
                    run(hwnd, "", tf!("Adding {0}", repo), move || repos::add(&repo).map(|_| String::new()));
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
