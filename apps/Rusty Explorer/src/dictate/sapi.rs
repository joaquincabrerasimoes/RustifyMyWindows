//! SAPI 5 desktop fallback.
use super::*;

pub(super) fn system_speech_language(list: &[SpeechLang]) -> String {
    let Some(cat) = instance(&CATEGORY_CLSID, &IID_CATEGORY) else {
        return String::new();
    };
    let set: unsafe extern "system" fn(*mut c_void, *const u16, i32) -> HRESULT = unsafe { method(cat.0, 15) };
    if unsafe { set(cat.0, wz(CAT).as_ptr(), 0) } < 0 {
        return String::new();
    }
    let get: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HRESULT = unsafe { method(cat.0, 20) };
    let mut p = null_mut();
    if unsafe { get(cat.0, &mut p) } < 0 || p.is_null() {
        return String::new();
    }
    let len = unsafe { (0..32768).position(|i| *p.add(i) == 0).unwrap_or(0) };
    let id = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, len) });
    unsafe { CoTaskMemFree(p as *mut c_void) };
    list.iter()
        .find(|l| l.token.eq_ignore_ascii_case(&id))
        .map_or_else(String::new, |l| l.tag.clone())
}

struct Com(*mut c_void);
impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { call0::<u32>(self.0, 2) };
        }
    }
}
unsafe fn method<T: Copy>(p: *mut c_void, slot: usize) -> T {
    std::mem::transmute_copy(&(*(*(p as *mut *mut *mut c_void)).add(slot)))
}
unsafe fn call0<R>(p: *mut c_void, slot: usize) -> R {
    let f: unsafe extern "system" fn(*mut c_void) -> R = method(p, slot);
    f(p)
}
fn instance(class: &GUID, iid: &GUID) -> Option<Com> {
    let mut p = null_mut();
    (unsafe { CoCreateInstance(class, null_mut(), 1, iid, &mut p) } >= 0 && !p.is_null()).then_some(Com(p))
}

#[repr(C)]
struct SpEvent {
    id_type: u32,
    stream: u32,
    offset: u64,
    wp: usize,
    lp: isize,
}
fn text_result(p: *mut c_void) -> String {
    let mut s: *mut u16 = null_mut();
    let mut n = 0u8;
    let f: unsafe extern "system" fn(*mut c_void, u32, u32, i32, *mut *mut u16, *mut u8) -> HRESULT = unsafe { method(p, 5) };
    if unsafe { f(p, 0, u32::MAX, 1, &mut s, &mut n) } < 0 || s.is_null() {
        return String::new();
    }
    let len = unsafe { (0..32768).position(|i| *s.add(i) == 0).unwrap_or(0) };
    let out = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(s, len) });
    unsafe { CoTaskMemFree(s as *mut c_void) };
    out
}

pub(super) fn recognize(h: HWND, target: HWND, fixed: &str) {
    let list = discover();
    if STOP.load(Ordering::SeqCst) || EPOCH.load(Ordering::SeqCst) != WORK_EPOCH.with(|e| e.get()) {
        return;
    }
    let keyboard = keyboard_language(target);
    let desired = if fixed.is_empty() { keyboard.as_str() } else { fixed };
    let system = system_speech_language(&list);
    let Some(lang) = choose(desired, &system, &list) else {
        post(h, Event::AddLanguage(desired.to_string()));
        return;
    };
    let name = display_name(&lang.tag);
    let ready = if lang.tag.eq_ignore_ascii_case(desired) {
        tf!("Listening in {0}", name)
    } else {
        tf!("Using {0} instead", name)
    };
    let Some(token) = instance(&TOKEN_CLSID, &IID_TOKEN) else {
        post(h, Event::Error(tr!("Speech recognition is unavailable.").into()));
        return;
    };
    let set_id: unsafe extern "system" fn(*mut c_void, *const u16, *const u16, i32) -> HRESULT = unsafe { method(token.0, 15) };
    if unsafe { set_id(token.0, null(), wz(&lang.token).as_ptr(), 0) } < 0 {
        post(h, Event::Error(tr!("The speech language could not be loaded.").into()));
        return;
    }
    let Some(reco) = instance(&RECO_CLSID, &IID_RECO) else {
        post(h, Event::Error(tr!("Speech recognition is unavailable.").into()));
        return;
    };
    let set_reco: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = unsafe { method(reco.0, 7) };
    if unsafe { set_reco(reco.0, token.0) } < 0 {
        post(h, Event::Error(tr!("The speech language could not be loaded.").into()));
        return;
    }
    let Some(audio) = instance(&AUDIO_CLSID, &IID_UNKNOWN) else {
        post(h, Event::MicPermission);
        return;
    };
    let set_input: unsafe extern "system" fn(*mut c_void, *mut c_void, i32) -> HRESULT = unsafe { method(reco.0, 9) };
    if STOP.load(Ordering::SeqCst) || EPOCH.load(Ordering::SeqCst) != WORK_EPOCH.with(|e| e.get()) {
        return;
    }
    if unsafe { set_input(reco.0, audio.0, 1) } < 0 {
        post(h, Event::MicPermission);
        return;
    }
    let mut cp = null_mut();
    let create: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT = unsafe { method(reco.0, 12) };
    if unsafe { create(reco.0, &mut cp) } < 0 || cp.is_null() {
        post(h, Event::Error(tr!("Speech recognition is unavailable.").into()));
        return;
    }
    let context = Com(cp);
    let mut gp = null_mut();
    let create_grammar: unsafe extern "system" fn(*mut c_void, u64, *mut *mut c_void) -> HRESULT = unsafe { method(context.0, 14) };
    if unsafe { create_grammar(context.0, 1, &mut gp) } < 0 || gp.is_null() {
        post(h, Event::Error(tr!("Dictation is unavailable for this language.").into()));
        return;
    }
    let grammar = Com(gp);
    let load: unsafe extern "system" fn(*mut c_void, *const u16, u32) -> HRESULT = unsafe { method(grammar.0, 20) };
    let active: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT = unsafe { method(grammar.0, 22) };
    if unsafe { load(grammar.0, null(), 0) } < 0 || unsafe { active(grammar.0, 1) } < 0 {
        post(h, Event::Error(tr!("Dictation is unavailable for this language.").into()));
        return;
    }
    let notify: unsafe extern "system" fn(*mut c_void) -> HRESULT = unsafe { method(context.0, 7) };
    let interest: unsafe extern "system" fn(*mut c_void, u64, u64) -> HRESULT = unsafe { method(context.0, 10) };
    let mask = (1u64 << 38) | (1u64 << 39) | (1u64 << 50) | (1u64 << 34) | (1u64 << 30) | (1u64 << 33);
    if unsafe { notify(context.0) } < 0 || unsafe { interest(context.0, mask, mask) } < 0 {
        return;
    }
    let state: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT = unsafe { method(reco.0, 17) };
    if unsafe { state(reco.0, 1) } < 0 {
        post(h, Event::Error(tr!("Speech recognition could not start.").into()));
        return;
    }
    post(h, Event::Ready(ready, lang.tag));
    let wait: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT = unsafe { method(context.0, 8) };
    let events: unsafe extern "system" fn(*mut c_void, u32, *mut SpEvent, *mut u32) -> HRESULT = unsafe { method(context.0, 11) };
    while !STOP.load(Ordering::SeqCst) && EPOCH.load(Ordering::SeqCst) == WORK_EPOCH.with(|e| e.get()) && unsafe { IsWindow(h) } != 0 {
        unsafe { wait(context.0, 250) };
        loop {
            let mut ev = SpEvent {
                id_type: 0,
                stream: 0,
                offset: 0,
                wp: 0,
                lp: 0,
            };
            let mut count = 0;
            if unsafe { events(context.0, 1, &mut ev, &mut count) } < 0 || count == 0 {
                break;
            }
            let id = ev.id_type & 0xffff;
            if (id == 38 || id == 39) && ev.lp != 0 {
                let result = Com(ev.lp as *mut c_void);
                let s = text_result(result.0);
                if !s.is_empty() {
                    post(h, if id == 38 { Event::Final(s) } else { Event::Partial(s) });
                }
            } else if id == 50 {
                post(h, Event::Level((ev.wp as u8).min(100)));
            } else if id == 34 {
                STOP.store(true, Ordering::SeqCst);
            }
        }
    }
    unsafe { state(reco.0, 3) };
}
