//! The programs chosen with "Always" (openwith.rs), kept where only an administrator can write:
//! `HKLM\SOFTWARE\RustyExplorer\Defaults\<SID>`. A program that runs as the user can't change one unseen: a change
//! goes through Windows' administrator prompt and a question of the elevated process, which such a program can't
//! answer either. A signature with a key of ours wouldn't help: whoever reads this source could make it too.
//!
//! Other programs ask Windows, in their own process, what opens a file. They get our choice when Windows' default
//! for that type is Rusty Explorer: for each type chosen here we register a kind of file (`RustyExplorer.File.<ext>`),
//! which the user picks once in Windows Settings. Windows' own choice (`UserChoice`) is never written here.
use crate::dialogs;
use crate::sys::*;
use crate::util::*;

const KEY: &str = r"SOFTWARE\RustyExplorer\Defaults";
const CAPS: &str = r"SOFTWARE\RustyExplorer\Capabilities";
const APPLICATIONS: &str = r"SOFTWARE\RegisteredApplications";
const NAME: &str = "Rusty Explorer";
/// Start of the kinds of file (ProgIDs) that are ours.
const CLASS: &str = "RustyExplorer.File.";

fn user_key(sid: &str) -> String {
    format!("{KEY}\\{sid}")
}
/// Extensions that can be kept: they become names in the registry, and a ProgID has 39 characters at most.
pub fn can_keep(ext: &str) -> bool {
    (1..=20).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-+".contains(&b))
}
/// What is kept for a type: the program's name, a tab, and how it is started.
pub fn get(ext: &str) -> Option<String> {
    reg_get_string(HKEY_LOCAL_MACHINE, &user_key(&crate::vfs::user_sid()), ext).filter(|s| !s.is_empty())
}
pub fn any() -> bool {
    !reg_value_names(HKEY_LOCAL_MACHINE, &user_key(&crate::vfs::user_sid())).is_empty()
}
/// Is this kind of file one that leads to us?
pub fn is_class(class: &str) -> bool {
    class.get(..CLASS.len()).is_some_and(|s| s.eq_ignore_ascii_case(CLASS))
}
/// Keep a program for a type. Asks for administrator rights and waits: call it on a thread.
pub fn set(ext: &str, kept: &str) -> bool {
    can_keep(ext) && crate::cpanel::run_elevated("defaults", &["set", &crate::vfs::user_sid(), ext, kept])
}
pub fn remove(ext: &str) -> bool {
    can_keep(ext) && crate::cpanel::run_elevated("defaults", &["remove", &crate::vfs::user_sid(), ext])
}

/// The part with administrator rights. Its arguments can come from any program, so the user is asked here.
pub fn elevated(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let user = |sid: &str| sid.starts_with("S-1-") && sid.len() < 190 && sid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let ok = match a[..] {
        ["set", sid, ext, kept] if user(sid) && can_keep(ext) => {
            let Some((name, how)) = kept.split_once('\t') else { return 2 };
            let Some(program) = crate::openwith::program_in(how) else { return 2 };
            if name.contains(['\r', '\n', '\t']) || how.contains(['\r', '\n', '\t']) {
                return 2;
            }
            // the program itself and not the name we were given, which could say anything
            let text = tf!("Always open .{0} files with this program?\n\n{1}\n\nChoose No if you didn't just ask for this.", ext, program);
            if !dialogs::confirm(0, tr!("Default apps"), &text) {
                return 1;
            }
            let ok = reg_set_string(HKEY_LOCAL_MACHINE, &user_key(sid), ext, kept);
            if ok && !register(ext, &program) {
                warn!("defaults: .{ext} couldn't be registered for other programs");
            }
            ok
        }
        ["remove", sid, ext] if user(sid) && can_keep(ext) => reg_delete_value(HKEY_LOCAL_MACHINE, &user_key(sid), ext),
        _ => return 2,
    };
    !ok as i32
}
/// Offer Rusty Explorer in Windows Settings as the program for a type. It looks like the type did before.
fn register(ext: &str, program: &str) -> bool {
    let id = format!("{CLASS}{ext}");
    let class = format!(r"SOFTWARE\Classes\{id}");
    let hklm = |key: &str, name: &str, data: &str| reg_set_string(HKEY_LOCAL_MACHINE, key, name, data);
    let exe = exe_path();
    let mut ok = true;
    if !crate::openwith::leads_to_us(ext) || reg_get_string(HKEY_LOCAL_MACHINE, &class, "").is_none() {
        let (about, icon) = crate::openwith::look_of(ext);
        let icon = icon.or_else(|| program.contains(":\\").then(|| format!("{program},0"))).unwrap_or_else(|| format!("{exe},0"));
        ok &= hklm(&class, "", &about.unwrap_or_else(|| format!(".{ext}"))) && hklm(&format!(r"{class}\DefaultIcon"), "", &icon);
    }
    ok &= hklm(&format!(r"{class}\Application"), "ApplicationName", NAME)
        && hklm(&format!(r"{class}\shell\open\command"), "", &format!("\"{exe}\" \"%1\""))
        && hklm(&format!(r"SOFTWARE\Classes\.{ext}\OpenWithProgids"), &id, "")
        && hklm(CAPS, "ApplicationName", NAME)
        && hklm(CAPS, "ApplicationDescription", tr!("Opens each file with the app you chose in Rusty Explorer."))
        && hklm(CAPS, "ApplicationIcon", &format!("{exe},0"))
        && hklm(&format!(r"{CAPS}\FileAssociations"), &format!(".{ext}"), &id)
        // last: Windows reads the rest through it
        && hklm(APPLICATIONS, NAME, CAPS);
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) };
    ok
}
/// Everything above, when Rusty Explorer is uninstalled (by the installer, with administrator rights).
pub fn unregister() {
    for dotted in reg_value_names(HKEY_LOCAL_MACHINE, &format!(r"{CAPS}\FileAssociations")) {
        let ext = dotted.trim_start_matches('.');
        if can_keep(ext) {
            reg_delete_value(HKEY_LOCAL_MACHINE, &format!(r"SOFTWARE\Classes\.{ext}\OpenWithProgids"), &format!("{CLASS}{ext}"));
            reg_delete_tree(HKEY_LOCAL_MACHINE, &format!(r"SOFTWARE\Classes\{CLASS}{ext}"));
        }
    }
    if reg_get_string(HKEY_LOCAL_MACHINE, APPLICATIONS, NAME).as_deref() == Some(CAPS) {
        reg_delete_value(HKEY_LOCAL_MACHINE, APPLICATIONS, NAME);
    }
    reg_delete_tree(HKEY_LOCAL_MACHINE, CAPS);
    reg_delete_tree(HKEY_LOCAL_MACHINE, KEY);
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) };
}
