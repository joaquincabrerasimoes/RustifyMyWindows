//! Windows.Media.SpeechRecognition ABI from Windows SDK 10.0.26100.0.
use super::*;
use crate::quick::winrt::{self as wr, factory, get_obj, get_string, iid, HStr};
use crate::util::Com as WCom;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering as AtomicOrdering};

const STATICS: GUID = iid("87a35eac-a7dc-4b0b-bcc9-24f47c0b7ebf");
const FACTORY: GUID = iid("60c488dd-7fb8-4033-ac70-d046f64818e1");
const LANG_FACTORY: GUID = iid("9b0252ac-0c27-44f8-b792-9793fb66c63e");
const RECO2: GUID = iid("63c9baf1-91e3-4ea4-86a1-7c3867d084a6");
const TOPIC_FACTORY: GUID = iid("6e6863df-ec05-47d7-a5df-56a3431e58d2");
const CONSTRAINT: GUID = iid("79ac1628-4d68-43c4-8911-40dc4101b55b");
const UNKNOWN: GUID = iid("00000000-0000-0000-c000-000000000046");
const AGILE: GUID = iid("94ea2b94-e9cc-49e0-c0ff-ee64ca8f5b90");
// TypedEventHandler<Session, Completed>, <Session, Result>, <Recognizer, Hypothesis>.
const COMPLETED: GUID = iid("8103c018-7952-59f9-9f41-23b17d6e452d");
const RESULT: GUID = iid("26192073-a2c9-527d-9bd3-911c05e0011e");
const HYPOTHESIS: GUID = iid("4cb45aba-7573-545a-b29a-e9be35bd4682");

pub(super) fn languages() -> Vec<SpeechLang> {
    let Some(statics) = factory("Windows.Media.SpeechRecognition.SpeechRecognizer", &STATICS) else {
        return vec![];
    };
    let Some(view) = get_obj(&statics, 7) else { return vec![] };
    wr::vector_items(&view)
        .into_iter()
        .filter_map(|l| {
            let tag = get_string(&l, 6);
            (!tag.is_empty()).then(|| SpeechLang { tag, token: String::new() })
        })
        .collect()
}

fn lang(tag: &str) -> Option<WCom> {
    let fac = factory("Windows.Globalization.Language", &LANG_FACTORY)?;
    let mut p = null_mut();
    let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT = unsafe { fac.f(6) };
    (unsafe { f(fac.0, HStr::new(tag).0, &mut p) } == 0 && !p.is_null()).then_some(WCom(p))
}
fn create(tag: &str) -> Result<(WCom, WCom), i32> {
    let language = lang(tag).ok_or(-1)?;
    let fac = factory("Windows.Media.SpeechRecognition.SpeechRecognizer", &FACTORY).ok_or(-1)?;
    let mut p = null_mut();
    let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT = unsafe { fac.f(6) };
    let hr = unsafe { f(fac.0, language.0, &mut p) };
    if hr < 0 || p.is_null() {
        return Err(hr);
    }
    let reco = WCom(p);
    let topic_fac = factory("Windows.Media.SpeechRecognition.SpeechRecognitionTopicConstraint", &TOPIC_FACTORY).ok_or(-1)?;
    let mut p = null_mut();
    let hint = HStr::new("");
    let topic: unsafe extern "system" fn(*mut c_void, i32, *mut c_void, *mut *mut c_void) -> HRESULT = unsafe { topic_fac.f(6) };
    let hr = unsafe { topic(topic_fac.0, 1, hint.0, &mut p) }; // SpeechRecognitionScenario_Dictation
    if hr < 0 || p.is_null() {
        return Err(hr);
    }
    let topic = WCom(p);
    let constraints = get_obj(&reco, 7).ok_or(-1)?;
    let iface = unsafe { topic.query(&CONSTRAINT) }.ok_or(-1)?;
    let append: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = unsafe { constraints.f(13) };
    let hr = unsafe { append(constraints.0, iface.0) };
    if hr < 0 {
        return Err(hr);
    }
    let op = action(&reco, 10)?;
    wait_op(&op, 12_000)?;
    let compiled = get_obj(&op, 8).ok_or(-1)?;
    if wr::get_i32(&compiled, 6) != Some(0) {
        return Err(-1);
    }
    let reco2 = unsafe { reco.query(&RECO2) }.ok_or(-1)?;
    let session = get_obj(&reco2, 6).ok_or(-1)?;
    Ok((reco2, session))
}

#[repr(C)]
struct Handler {
    vt: *const *const c_void,
    refs: AtomicU32,
    id: GUID,
    h: HWND,
    epoch: u64,
    completed: AtomicBool,
    status: AtomicI32,
    kind: u8,
}
unsafe impl Send for Handler {}
unsafe impl Sync for Handler {}
#[repr(transparent)]
struct Vtable([*const c_void; 4]);
unsafe impl Sync for Vtable {}
static VTABLE: Vtable = Vtable([
    query as *const c_void,
    add_ref as *const c_void,
    release as *const c_void,
    invoke as *const c_void,
]);
fn handler(h: HWND, epoch: u64, kind: u8) -> *mut Handler {
    let id = match kind {
        0 => COMPLETED,
        1 => RESULT,
        _ => HYPOTHESIS,
    };
    Box::into_raw(Box::new(Handler {
        vt: VTABLE.0.as_ptr(),
        refs: AtomicU32::new(1),
        id,
        h,
        epoch,
        completed: AtomicBool::new(false),
        status: AtomicI32::new(0),
        kind,
    }))
}
unsafe extern "system" fn query(this: *mut Handler, id: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if this.is_null() || id.is_null() || out.is_null() {
        return -2147467261;
    }
    *out = null_mut();
    if *id == UNKNOWN || *id == AGILE || *id == (*this).id {
        *out = this.cast();
        add_ref(this);
        0
    } else {
        -2147467262
    }
}
unsafe extern "system" fn add_ref(this: *mut Handler) -> u32 {
    (*this).refs.fetch_add(1, AtomicOrdering::Relaxed) + 1
}
unsafe extern "system" fn release(this: *mut Handler) -> u32 {
    let n = (*this).refs.fetch_sub(1, AtomicOrdering::Release) - 1;
    if n == 0 {
        std::sync::atomic::fence(AtomicOrdering::Acquire);
        drop(Box::from_raw(this));
    }
    n
}
unsafe extern "system" fn invoke(this: *mut Handler, _sender: *mut c_void, args: *mut c_void) -> HRESULT {
    let _ = std::panic::catch_unwind(|| {
        let h = unsafe { &*this };
        if h.kind == 0 {
            if !args.is_null() {
                let a = WCom(args);
                unsafe {
                    let f: unsafe extern "system" fn(*mut c_void) -> u32 = a.f(1);
                    f(a.0);
                }
                h.status.store(wr::get_i32(&a, 6).unwrap_or(-1), AtomicOrdering::SeqCst);
            }
            h.completed.store(true, AtomicOrdering::SeqCst);
            return;
        }
        if args.is_null() {
            return;
        }
        let a = WCom(args);
        // The event owns args. Keep our temporary reference balanced.
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void) -> u32 = a.f(1);
            f(a.0);
        }
        let text = if h.kind == 1 {
            get_obj(&a, 6).and_then(|r| (wr::get_i32(&r, 6) == Some(0)).then(|| get_string(&r, 7)))
        } else {
            get_obj(&a, 6).map(|hyp| get_string(&hyp, 6))
        };
        if let Some(s) = text {
            if !s.is_empty() {
                super::post_epoch(h.h, h.epoch, if h.kind == 1 { Event::Final(s) } else { Event::Partial(s) });
            }
        }
    });
    0
}
fn subscribe(o: &WCom, slot: usize, h: *mut Handler) -> Option<i64> {
    let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> HRESULT = unsafe { o.f(slot) };
    let mut token = 0i64;
    (unsafe { f(o.0, h.cast(), &mut token) } == 0).then_some(token)
}
fn unsubscribe(o: &WCom, slot: usize, token: i64) {
    let f: unsafe extern "system" fn(*mut c_void, i64) -> HRESULT = unsafe { o.f(slot) };
    unsafe { f(o.0, token) };
}
fn action(o: &WCom, slot: usize) -> Result<WCom, i32> {
    let mut p = null_mut();
    let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT = unsafe { o.f(slot) };
    let hr = unsafe { f(o.0, &mut p) };
    if hr < 0 || p.is_null() {
        Err(hr)
    } else {
        Ok(WCom(p))
    }
}
fn wait_op(op: &WCom, timeout_ms: u64) -> Result<(), i32> {
    let info = unsafe { op.query(&wr::IID_IASYNCINFO) }.ok_or(-1)?;
    let started = Instant::now();
    loop {
        match wr::get_i32(&info, 7) {
            Some(1) => return Ok(()),
            Some(3) => return Err(wr::get_i32(&info, 8).unwrap_or(-1)),
            Some(0) => {}
            _ => return Err(-1),
        }
        if STOP.load(Ordering::SeqCst) || started.elapsed().as_millis() >= timeout_ms as u128 {
            let cancel: unsafe extern "system" fn(*mut c_void) -> HRESULT = unsafe { info.f(9) };
            unsafe { cancel(info.0) };
            return Err(-1);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
pub(super) fn run(h: HWND, epoch: u64, tag: &str) -> Result<(), i32> {
    let (reco, session) = create(tag)?;
    // TimeSpan is in 100 ns ticks. The bar's own silence limit remains 30 s.
    let timeout: unsafe extern "system" fn(*mut c_void, i64) -> HRESULT = unsafe { session.f(7) };
    unsafe { timeout(session.0, 200_000_000) };
    let done = handler(h, epoch, 0);
    let final_result = handler(h, epoch, 1);
    let partial = handler(h, epoch, 2);
    let tokens = (
        subscribe(&session, 14, done),
        subscribe(&session, 16, final_result),
        subscribe(&reco, 9, partial),
    );
    if tokens.0.is_none() || tokens.1.is_none() || tokens.2.is_none() {
        if let Some(t) = tokens.0 {
            unsubscribe(&session, 15, t)
        }
        if let Some(t) = tokens.1 {
            unsubscribe(&session, 17, t)
        }
        if let Some(t) = tokens.2 {
            unsubscribe(&reco, 10, t)
        }
        unsafe {
            release(done);
            release(final_result);
            release(partial);
        }
        return Err(-1);
    }
    let result = (|| {
        let started = action(&session, 8)?;
        wait_op(&started, 12_000)?;
        super::post_epoch(
            h,
            epoch,
            Event::Ready(tf!("Listening in {0}", super::display_name(tag)), tag.into()),
        );
        while !STOP.load(Ordering::SeqCst) && EPOCH.load(Ordering::SeqCst) == epoch && unsafe { IsWindow(h) } != 0 {
            if unsafe { (*done).completed.swap(false, AtomicOrdering::SeqCst) } {
                if !matches!(unsafe { (*done).status.load(AtomicOrdering::SeqCst) }, 0 | 7) {
                    return Err(-1);
                }
                let restarted = action(&session, 8)?;
                wait_op(&restarted, 12_000)?;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    })();
    // CancelAsync closes capture promptly; release COM objects on this worker thread.
    if let Ok(cancel) = action(&session, 11) {
        let _ = wr::wait(&cancel, 2_000);
    }
    if let Some(t) = tokens.0 {
        unsubscribe(&session, 15, t)
    }
    if let Some(t) = tokens.1 {
        unsubscribe(&session, 17, t)
    }
    if let Some(t) = tokens.2 {
        unsubscribe(&reco, 10, t)
    }
    unsafe {
        release(done);
        release(final_result);
        release(partial);
    }
    result
}
