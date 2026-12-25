//! The keyboard layouts and input methods the user switches between: the taskbar's language
//! button, its list, and Win+Space. The list and the switch go through the Text Services
//! Framework, which knows input methods (Japanese, Chinese...) as well as plain layouts.
//! Everything here is for the taskbar's thread.
use crate::sys::*;
use crate::util::*;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;

const CLSID_PROFILES: GUID = guid(0x33C53A50, 0xF456, 0x4884, [0xB0, 0x49, 0x85, 0xFD, 0x64, 0x3E, 0xCF, 0xED]);
const IID_PROFILE_MGR: GUID = guid(0x71C6E74C, 0x0F28, 0x11D8, [0xA8, 0x2A, 0x00, 0x06, 0x5B, 0x84, 0x43, 0x5C]);
const CAT_KEYBOARD: GUID = guid(0x34745C63, 0xB2F0, 0x4784, [0x8B, 0x67, 0x5E, 0x12, 0xC8, 0x70, 0x1A, 0x31]);
const LAYOUTS: &str = r"SYSTEM\CurrentControlSet\Control\Keyboard Layouts";
const LAYOUT: u32 = 2;
const WM_INPUTLANGCHANGEREQUEST: u32 = 0x50;

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetKeyboardLayout(thread: u32) -> isize;
    fn GetKeyboardLayoutList(n: i32, out: *mut isize) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetLocaleInfoW(lcid: u32, what: u32, out: *mut u16, n: i32) -> i32;
}
#[link(name = "shlwapi", kind = "raw-dylib")]
extern "system" {
    fn SHLoadIndirectString(src: *const u16, out: *mut u16, n: u32, reserved: *mut *mut c_void) -> HRESULT;
}

/// TF_INPUTPROCESSORPROFILE
#[repr(C)]
#[derive(Clone, Copy)]
struct Profile {
    kind: u32,
    lang: u16,
    clsid: GUID,
    profile: GUID,
    category: GUID,
    substitute: isize,
    caps: u32,
    hkl: isize,
    flags: u32,
}

#[derive(Clone)]
pub struct Input {
    p: Profile,
    /// "ENG"
    pub code: String,
    /// "English (United States)"
    pub language: String,
    /// "United States-International"
    pub layout: String,
}

thread_local! {
    static INPUTS: RefCell<Vec<Input>> = const { RefCell::new(Vec::new()) };
    static LOADED: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
    static NOW: Cell<usize> = const { Cell::new(0) };
    /// The last window in front that isn't ours: whose layout counts, and gets the new one.
    static FRONT: Cell<HWND> = const { Cell::new(0) };
}

pub fn count() -> usize {
    INPUTS.with(|v| v.borrow().len())
}
pub fn all() -> Vec<Input> {
    INPUTS.with(|v| v.borrow().clone())
}
pub fn now() -> usize {
    NOW.with(|n| n.get()).min(count().saturating_sub(1))
}

fn locale(lang: u16, what: u32) -> String {
    let mut b = [0u16; 128];
    unsafe { GetLocaleInfoW(lang as u32, what, b.as_mut_ptr(), 128) };
    from_wz(&b)
}
/// The registry key of a layout: its high word is the key's number, or 0xF000 + a "Layout Id".
fn layout_key(hkl: isize) -> String {
    let hi = (hkl as u32) >> 16;
    if hi & 0xF000 != 0xF000 {
        return format!("{hi:08x}");
    }
    static IDS: std::sync::OnceLock<Vec<(u32, String)>> = std::sync::OnceLock::new();
    let ids = IDS.get_or_init(|| {
        crate::cpanel::reg_keys(HKEY_LOCAL_MACHINE, LAYOUTS)
            .into_iter()
            .filter_map(|k| {
                let id = reg_get_string(HKEY_LOCAL_MACHINE, &format!("{LAYOUTS}\\{k}"), "Layout Id")?;
                Some((u32::from_str_radix(&id, 16).ok()?, k))
            })
            .collect()
    });
    ids.iter().find(|x| x.0 == hi & 0xFFF).map(|x| x.1.clone()).unwrap_or_else(|| format!("{:08x}", hkl as u32 & 0xFFFF))
}
fn indirect(s: &str) -> Option<String> {
    let mut b = [0u16; 260];
    let ok = s.starts_with('@') && unsafe { SHLoadIndirectString(wz(s).as_ptr(), b.as_mut_ptr(), 260, std::ptr::null_mut()) } == 0;
    ok.then(|| from_wz(&b)).filter(|s| !s.is_empty())
}
fn guid_text(g: &GUID) -> String {
    let d = g.data4;
    format!("{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}", g.data1, g.data2, g.data3, d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7])
}
fn name(p: &Profile) -> String {
    let key = if p.kind == LAYOUT { format!("{LAYOUTS}\\{}", layout_key(p.hkl)) } else { format!(r"SOFTWARE\Microsoft\CTF\TIP\{}\LanguageProfile\0x{:08x}\{}", guid_text(&p.clsid), p.lang, guid_text(&p.profile)) };
    let (shown, plain) = if p.kind == LAYOUT { ("Layout Display Name", "Layout Text") } else { ("Display Description", "Description") };
    let get = |v| reg_get_string(HKEY_LOCAL_MACHINE, &key, v);
    get(shown).and_then(|s| indirect(&s)).or_else(|| get(plain)).unwrap_or_default()
}

fn manager() -> Option<Com> {
    let mut p = std::ptr::null_mut();
    let r = unsafe { CoCreateInstance(&CLSID_PROFILES, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_PROFILE_MGR, &mut p) };
    (r >= 0 && !p.is_null()).then(|| Com(p))
}
fn read() -> Vec<Input> {
    type Enum = unsafe extern "system" fn(*mut c_void, u16, *mut *mut c_void) -> HRESULT;
    type Next = unsafe extern "system" fn(*mut c_void, u32, *mut Profile, *mut u32) -> HRESULT;
    let mut v = vec![];
    let Some(m) = manager() else { return v };
    unsafe {
        let mut p = std::ptr::null_mut();
        if m.f::<Enum>(6)(m.0, 0, &mut p) < 0 || p.is_null() {
            return v;
        }
        let list = Com(p);
        loop {
            let (mut p, mut n): (Profile, u32) = (zeroed(), 0);
            if list.f::<Next>(4)(list.0, 1, &mut p, &mut n) != 0 || n == 0 {
                break;
            }
            // enabled (2) and not standing in for an input method (4); no speech or handwriting
            if p.flags & 6 == 2 && (p.kind == LAYOUT || p.category == CAT_KEYBOARD) {
                // like Windows: from the language's own name (ENG, ESP, DEU), or its code (JPN)
                let mut code: String = locale(p.lang, 0x04 /*LOCALE_SNATIVELANGNAME*/).chars().take(3).collect::<String>().to_uppercase();
                if code.chars().count() < 3 || !code.chars().all(|c| c.is_alphabetic() && (c as u32) < 0x530) {
                    code = [0x67 /*LOCALE_SISO639LANGNAME2*/, 0x59 /*LOCALE_SISO639LANGNAME*/].iter().map(|w| locale(p.lang, *w)).find(|s| !s.is_empty()).unwrap_or_default().to_uppercase();
                }
                v.push(Input { code, language: locale(p.lang, 0x02 /*LOCALE_SLOCALIZEDDISPLAYNAME*/), layout: name(&p), p });
            }
        }
    }
    v
}

fn loaded() -> Vec<isize> {
    let mut b = [0isize; 64];
    let n = unsafe { GetKeyboardLayoutList(64, b.as_mut_ptr()) };
    b[..n.clamp(0, 64) as usize].to_vec()
}
/// Read the list again: always, or only when Windows loaded or dropped a layout.
pub fn refresh(always: bool) -> bool {
    let l = loaded();
    if !always && LOADED.with(|x| *x.borrow() == l) {
        return false;
    }
    LOADED.with(|x| *x.borrow_mut() = l);
    let v = read();
    let same = |a: &[Input], b: &[Input]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.p.hkl == b.p.hkl && a.p.lang == b.p.lang && a.layout == b.layout);
    let changed = INPUTS.with(|x| !same(&x.borrow(), &v));
    INPUTS.with(|x| *x.borrow_mut() = v);
    follow() | changed
}
/// Which one the window in front uses. True when it is another than before.
pub fn follow() -> bool {
    let h = unsafe { GetForegroundWindow() };
    if h != 0 && window_pid(h) != unsafe { GetCurrentProcessId() } {
        FRONT.with(|f| f.set(h));
    }
    let front = FRONT.with(|f| f.get());
    let hkl = unsafe { GetKeyboardLayout(if front != 0 { GetWindowThreadProcessId(front, std::ptr::null_mut()) } else { 0 }) };
    let at = INPUTS.with(|v| {
        let v = v.borrow();
        let same_lang = |i: &&Input| i.p.lang == hkl as u16;
        v.iter().position(|i| i.p.kind == LAYOUT && i.p.hkl as u32 == hkl as u32).or_else(|| v.iter().position(|i| i.p.kind != LAYOUT && same_lang(&i))).or_else(|| v.iter().position(|i| same_lang(&i)))
    });
    match at {
        Some(i) => NOW.with(|n| n.replace(i)) != i,
        None => false,
    }
}
/// Type with this one from now on.
pub fn choose(i: usize) {
    type Activate = unsafe extern "system" fn(*mut c_void, u32, u16, *const GUID, *const GUID, isize, u32) -> HRESULT;
    let Some(x) = INPUTS.with(|v| v.borrow().get(i).cloned()) else { return };
    let p = &x.p;
    let r = manager().map(|m| unsafe { m.f::<Activate>(3)(m.0, p.kind, p.lang, &p.clsid, &p.profile, p.hkl, 0x2000_0000 /*FORSESSION*/ | 4 /*DONTCARECURRENTINPUTLANGUAGE*/) });
    if r != Some(0) {
        warn!("input: {} ({}) wasn't chosen by the text services: {r:x?}", x.language, x.layout);
    }
    let front = FRONT.with(|f| f.get());
    if p.kind == LAYOUT && front != 0 {
        // (a program that doesn't use them)
        unsafe { PostMessageW(front, WM_INPUTLANGCHANGEREQUEST, 0, p.hkl) };
    }
    NOW.with(|n| n.set(i));
}

#[cfg(test)]
mod tests {
    #[test]
    fn lists_the_layouts_of_this_pc() {
        std::thread::spawn(|| {
            crate::util::com_init();
            super::refresh(true);
            for i in super::all() {
                println!("input: {} | {} | {}", i.code, i.language, i.layout);
                assert!(!i.code.is_empty() && !i.language.is_empty() && !i.layout.is_empty());
            }
            assert!(super::count() >= 1);
        })
        .join()
        .unwrap();
    }
}
