//! The Plugin store page of the Rustify My Windows section: the official plugins (updates.rs installs them) and the
//! ones of the GitHub repositories the user added (plugins/repos.rs).
use super::pages::Ctl;
use super::plugins::{busy, confirm_dll, run, Plug};
use super::{own, updates, Cp, Hot, Page, Pen};
use crate::dialogs::{self, Field};
use crate::plugins::manifest::{Kind, Manifest};
use crate::plugins::repos::{self, Offer};
use crate::plugins::Plugin;
use crate::sys::*;
use crate::util::*;

pub const STORE: &str = "Plugin store";
const GUIDE: &str = "https://github.com/joaquincabrerasimoes/RustifyMyWindows/blob/main/docs/plugins.md#publishing";

/// The updates that change nothing the user has to know about: not from a program to a DLL.
fn quiet(list: Vec<(Plugin, Offer)>) -> Vec<Offer> {
    list.into_iter().filter(|(p, o)| o.m.kind == Kind::Exe || p.m.kind == Kind::Dll).map(|x| x.1).collect()
}

/// One of the pages that show plugins was opened.
pub(super) fn opened(page: &Page) {
    // the store is for looking; the others only do it when looking for updates is on
    if *page == own::page(STORE) || (*page == own::page(own::PLUGINS) || *page == own::page(updates::UPDATES)) && updates::looks() {
        repos::look(false);
    }
}

impl Cp {
    pub(super) fn draw_store(&self, p: &mut Pen) {
        let hot = Hot::Plug;
        p.para(tr!("Install plugins one by one, without the installer. Add a GitHub repository to get the plugins of other people, or your own."), p.t.dim);
        let look = if repos::looking() || updates::looking() { "Looking\u{2026}" } else { tr!("Look again") };
        p.links_flow(&[(tr!("Add a repository").to_string(), hot(Plug::AddRepo)), (look.to_string(), hot(Plug::Look)), (tr!("Installed plugins").to_string(), Hot::Nav(own::page(own::PLUGINS))), (tr!("Publish your own").to_string(), hot(Plug::Guide))], p.f.ui);
        let busy = busy();
        if let Some((_, what)) = &busy {
            p.para(&format!("{what}\u{2026}"), p.t.accent);
        }

        p.section(tr!("Rustify My Windows"));
        self.draw_official(p);

        for r in repos::repos() {
            p.section(&r.name);
            if !r.error.is_empty() {
                p.para(&r.error, p.t.warn);
            }
            if r.offers.is_empty() {
                p.para(if repos::looking() { "Looking\u{2026}" } else { tr!("No plugins to install.") }, p.t.dim);
            }
            for o in &r.offers {
                let have = repos::installed(&o.m.id);
                let ours = have.as_ref().is_some_and(|h| repos::source(h).is_some_and(|s| s.eq_ignore_ascii_case(&r.name)));
                let newer = have.as_ref().filter(|_| ours).and_then(|h| repos::update_of(h, std::slice::from_ref(&r)));
                let ctl = match &have {
                    _ if busy.is_some() => Ctl::None,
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
                p.plugin(&o.m, dir, &status, ctl, Plug::Get(r.name.clone(), o.m.id.clone()), &[]);
            }
            p.gap(6);
            p.links_flow(&[(tr!("Open on GitHub").to_string(), hot(Plug::RepoPage(r.name.clone()))), (tr!("Remove this repository").to_string(), hot(Plug::RemoveRepo(r.name.clone())))], p.f.ui);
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
            let ctl = if busy.is_some() { Ctl::None } else { Ctl::Button(tr!("Update").into()) };
            p.plugin(&m, &h.dir, &status, ctl, Plug::Get(o.repo.clone(), o.m.id.clone()), &[]);
        }
    }

    pub(super) fn store_act(&mut self, a: Plug) {
        let hwnd = self.hwnd;
        match a {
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
                if dialogs::confirm(hwnd, tr!("Plugin store"), &tf!("Remove {0} from the store? Its plugins that are installed stay, but don't get updates any more.", r)) {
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
                let Some(o) = repos::repos().into_iter().find(|r| r.name == repo).and_then(|r| r.offers.into_iter().find(|o| o.m.id == id)) else { return };
                let have = repos::installed(&id);
                if have.is_none() {
                    let ask = tf!("Install {0} from {1}?\n\nIt is a program: it can do anything you can on this PC, and nobody at Rustify My Windows has checked it. It is turned on right away.", o.m.name, repo);
                    if message_box(hwnd, &ask, tr!("Plugin store"), MB_YESNO | MB_ICONQUESTION) != IDYES {
                        return;
                    }
                }
                if o.m.kind == Kind::Dll && have.as_ref().is_none_or(|h| h.m.kind == Kind::Exe) && !confirm_dll(hwnd, &o.m.name) {
                    return;
                }
                let what = format!("{} {}", if have.is_some() { tr!("Updating") } else { tr!("Installing") }, o.m.name);
                run(hwnd, &id.clone(), what, move || repos::install(&repo, &id).map(|_| String::new()));
            }
            Plug::GetAll => {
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
