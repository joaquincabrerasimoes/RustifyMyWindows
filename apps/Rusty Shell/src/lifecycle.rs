//! Activity ownership and context bookkeeping for the experimental shell.
use std::ffi::c_void;
use std::collections::HashMap;
use std::ptr::null_mut;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

type Handle = isize;
const COINIT_MULTITHREADED: u32 = 0;
const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;
const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
const TOKEN_QUERY: u32 = 0x0008;
const TOKEN_USER: u32 = 1;
const IID_IDEFERRAL: Guid = Guid(0xd6269732, 0x3b7f, 0x46a7, [0xb4, 0x0b, 0x4f, 0xdc, 0xa2, 0xa2, 0xc6, 0x93]);

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Guid(pub u32, pub u16, pub u16, pub [u8; 8]);

#[repr(C)]
struct HostInfo {
    psm_key: [u8; 0x1d0],
    sid: [u8; 0x44],
    session_id: u32,
    mode: u32,
    reserved: u32,
    host_id: u64,
}

#[repr(C)]
struct ActivityProperties([u64; 0x188 / 8]);

const _: [(); 0x228] = [(); std::mem::size_of::<HostInfo>()];
const _: [(); 0x188] = [(); std::mem::size_of::<ActivityProperties>()];

type PsmCreateKey = unsafe extern "system" fn(*const u16, *const u16, *mut u8, *mut u32) -> i32;
type PsmCreateKeyDynamic = unsafe extern "system" fn(*const u16, *const u16, *const Guid, *mut u8, *mut u32) -> i32;
type HamPopulate = unsafe extern "system" fn(*const u16, *const u16, u32, *mut ActivityProperties) -> i32;

fn wide(value: &str) -> Vec<u16> { value.encode_utf16().chain(Some(0)).collect() }
fn activity_name(context_id: u32, background: bool) -> String {
    format!("{}{{\"CID\":\"{context_id}\",\"IsBackground\":{background}}}",
        if background { "BackgroundWindow" } else { "ForegroundWindow" })
}

// A host belongs to the signed-in user. Callers with another run-as context must use that user's token.
fn host_info(app_id: &str, host_id: u64, component: Guid) -> Result<HostInfo, String> {
    let aumid = wide(app_id);
    let mut family_len = 0;
    let mut relative_len = 0;
    let first = unsafe { ParseApplicationUserModelId(aumid.as_ptr(), &mut family_len, null_mut(), &mut relative_len, null_mut()) };
    if first != ERROR_INSUFFICIENT_BUFFER || family_len == 0 || relative_len == 0 {
        return Err(format!("ParseApplicationUserModelId sizes: {first}"));
    }
    let mut family = vec![0u16; family_len as usize];
    let mut relative = vec![0u16; relative_len as usize];
    let status = unsafe {
        ParseApplicationUserModelId(aumid.as_ptr(), &mut family_len, family.as_mut_ptr(), &mut relative_len, relative.as_mut_ptr())
    };
    if status != 0 { return Err(format!("ParseApplicationUserModelId: {status}")); }
    let mut count = 0;
    let mut chars = 0;
    let first = unsafe { GetPackagesByPackageFamily(family.as_ptr(), &mut count, null_mut(), &mut chars, null_mut()) };
    if first != ERROR_INSUFFICIENT_BUFFER || count != 1 || chars == 0 {
        return Err(format!("package family must resolve to exactly one installed package: {first}, count={count}"));
    }
    let mut package = vec![0u16; chars as usize];
    let mut pointers = [null_mut(); 1];
    let status = unsafe {
        GetPackagesByPackageFamily(family.as_ptr(), &mut count, pointers.as_mut_ptr(), &mut chars, package.as_mut_ptr())
    };
    if status != 0 || count != 1 || pointers[0].is_null() { return Err(format!("GetPackagesByPackageFamily: {status}")); }
    let mut host = HostInfo {
        psm_key: [0; 0x1d0], sid: [0; 0x44], session_id: 0, mode: 2, reserved: 0, host_id,
    };
    if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut host.session_id) } == 0 {
        return Err("ProcessIdToSessionId failed".into());
    }
    let mut token = 0;
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 { return Err("OpenProcessToken failed".into()); }
    let sid_result = (|| {
        let mut bytes = 0;
        unsafe { GetTokenInformation(token, TOKEN_USER, null_mut(), 0, &mut bytes); }
        if bytes < std::mem::size_of::<usize>() as u32 || bytes > 4096 { return Err("TokenUser size is invalid".into()); }
        let mut data = vec![0u64; (bytes as usize + 7) / 8];
        if unsafe { GetTokenInformation(token, TOKEN_USER, data.as_mut_ptr().cast(), bytes, &mut bytes) } == 0 {
            return Err("GetTokenInformation(TokenUser) failed".into());
        }
        let sid = unsafe { *(data.as_ptr().cast::<*const c_void>()) };
        if sid.is_null() || unsafe { IsValidSid(sid) } == 0 || unsafe { GetLengthSid(sid) } > host.sid.len() as u32 {
            return Err("TokenUser SID is invalid".into());
        }
        let status = unsafe { RtlCopySid(host.sid.len() as u32, host.sid.as_mut_ptr().cast(), sid) };
        if status < 0 { return Err(format!("RtlCopySid: {status:#010x}")); }
        Ok(())
    })();
    unsafe { CloseHandle(token); }
    sid_result?;
    let kernel = load_system("kernelbase.dll")?;
    let result = (|| {
        let mut length = host.psm_key.len() as u32;
        let status = if component == Guid::default() {
            let function: PsmCreateKey = unsafe { std::mem::transmute(required(kernel, b"PsmCreateKey\0")?) };
            unsafe { function(pointers[0], relative.as_ptr(), host.psm_key.as_mut_ptr(), &mut length) }
        } else {
            let function: PsmCreateKeyDynamic = unsafe { std::mem::transmute(required(kernel, b"PsmCreateKeyWithDynamicId\0")?) };
            unsafe { function(pointers[0], relative.as_ptr(), &component, host.psm_key.as_mut_ptr(), &mut length) }
        };
        if status != 0 { Err(format!("PsmCreateKey: {status:#010x}")) } else { Ok(()) }
    })();
    unsafe { FreeLibrary(kernel); }
    result?;
    Ok(host)
}

fn activity_properties(ham: Handle, context_id: u32, background: bool, resource_set: Option<&str>) -> Result<ActivityProperties, String> {
    let name = wide(&activity_name(context_id, background));
    if name.len() > 64 { return Err("HAM activity name exceeds 63 UTF-16 characters".into()); }
    let set = resource_set.map(wide);
    let function: HamPopulate = unsafe { std::mem::transmute(required(ham, b"HamPopulateActivityPropertiesByClass\0")?) };
    let mut properties = ActivityProperties([0; 0x188 / 8]);
    let status = unsafe { function(name.as_ptr(), set.as_ref().map_or(std::ptr::null(), |value| value.as_ptr()),
        if background { 8 } else { 7 }, &mut properties) };
    if status != 0 { Err(format!("HamPopulateActivityPropertiesByClass: {status:#010x}")) } else { Ok(properties) }
}

type QueryUserToken = unsafe extern "system" fn(u64, *mut Handle) -> i32;

fn token_user_sid(token: Handle) -> Result<Vec<u64>, String> {
    let mut bytes = 0;
    unsafe { GetTokenInformation(token, TOKEN_USER, null_mut(), 0, &mut bytes); }
    if bytes < std::mem::size_of::<usize>() as u32 || bytes > 4096 { return Err("TokenUser size is invalid".into()); }
    let mut data = vec![0u64; (bytes as usize + 7) / 8];
    if unsafe { GetTokenInformation(token, TOKEN_USER, data.as_mut_ptr().cast(), bytes, &mut bytes) } == 0 {
        return Err("GetTokenInformation(TokenUser) failed".into());
    }
    Ok(data)
}

fn same_user_context(context: u64) -> Result<bool, String> {
    let module = load_system("usermgrcli.dll")?;
    let result = (|| {
        let query: QueryUserToken = unsafe { std::mem::transmute(required(module, b"UMgrQueryUserToken\0")?) };
        let mut requested = 0;
        let status = unsafe { query(context, &mut requested) };
        if status < 0 || requested == 0 { return Err(format!("UMgrQueryUserToken: {status:#010x}")); }
        let mut own = 0;
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut own) } == 0 {
            unsafe { CloseHandle(requested); }
            return Err("OpenProcessToken failed".into());
        }
        let compared = (|| {
            let a = token_user_sid(requested)?;
            let b = token_user_sid(own)?;
            let a_sid = unsafe { *(a.as_ptr().cast::<*const c_void>()) };
            let b_sid = unsafe { *(b.as_ptr().cast::<*const c_void>()) };
            if a_sid.is_null() || b_sid.is_null() { return Err("TokenUser SID is null".into()); }
            Ok(unsafe { EqualSid(a_sid, b_sid) } != 0)
        })();
        unsafe { CloseHandle(own); CloseHandle(requested); }
        compared
    })();
    unsafe { FreeLibrary(module); }
    result
}

pub fn inspect_host(app_id: &str) -> Result<(), String> {
    if !known_build()? { return Err("lifecycle ABI requires Windows build 26200".into()); }
    let host = host_info(app_id, 0, Guid::default())?;
    let ham = load_system("rmclient.dll")?;
    let result = activity_properties(ham, 1, false, None);
    unsafe { FreeLibrary(ham); }
    result?;
    println!("host record ready: session={} mode={} PSM key and activity properties accepted", host.session_id, host.mode);
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Activating,
    Starting,
    Active,
    Hidden,
    Stopping,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    ActivityCreated,
    ActivityStarted,
    Show,
    Hide,
    Stop,
}

// A transition never implies that HAM has accepted a call. The caller changes state after success.
pub fn transition(phase: Phase, event: Event) -> Result<Phase, &'static str> {
    match (phase, event) {
        (Phase::Activating, Event::ActivityCreated) => Ok(Phase::Starting),
        (Phase::Starting, Event::ActivityStarted) => Ok(Phase::Active),
        (Phase::Active, Event::Hide) => Ok(Phase::Hidden),
        (Phase::Hidden, Event::Show) => Ok(Phase::Active),
        (Phase::Active | Phase::Hidden | Phase::Starting, Event::Stop) => Ok(Phase::Stopping),
        (Phase::Active, Event::Show) | (Phase::Hidden, Event::Hide) | (Phase::Stopping, Event::Stop) => Ok(phase),
        _ => Err("invalid lifecycle transition"),
    }
}

#[derive(Clone, Debug)]
pub struct Window {
    pub activation_id: u64,
    pub window_id: u32,
    pub app_id: String,
    pub phase: Phase,
    pub visible: bool,
}

pub struct Api {
    _private: (),
}

impl Api {
    pub fn new() -> Result<Self, String> {
        if !known_build()? {
            return Err("lifecycle ABI requires Windows build 26200".into());
        }
        let shell = unsafe { GetShellWindow() };
        if shell == 0 {
            return Err("this process must own a shell window".into());
        }
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(shell, &mut pid) };
        if pid == 0 || pid != unsafe { GetCurrentProcessId() } {
            return Err("another process owns the shell window".into());
        }
        Ok(Self { _private: () })
    }
}

enum Command {
    Activating(Activation, Sender<Result<(), String>>),
    WindowAdded(u32, u64, bool, Sender<Result<(u32, Guid), String>>),
    Requested(u64, u32, PendingDeferral, Sender<Result<(), String>>),
    Attach(Window, Sender<Result<(), String>>),
    Started(u64, Sender<Result<(), String>>),
    Visibility(u32, bool, Sender<Result<(), String>>),
    Remove(u32, Sender<Result<(), String>>),
    Windows(Sender<Vec<Window>>),
    Ham(HamMessage),
    HamState(String),
    End,
}

struct Activation {
    id: u64,
    app_id: String,
    host_id: u64,
    component: Guid,
    run_as_user: u64,
    background: bool,
    options: u32,
    component_ui: bool,
    experience: String,
}

static ACTIVE: Mutex<Option<Sender<Command>>> = Mutex::new(None);
static HAM_SENDER: Mutex<Option<Sender<Command>>> = Mutex::new(None);
static WINDOW_LISTENER: Mutex<Option<fn(&[Window])>> = Mutex::new(None);

pub fn windows() -> Vec<Window> {
    let sender = ACTIVE.lock().ok().and_then(|value| value.clone());
    let Some(sender) = sender else { return Vec::new(); };
    let (reply, result) = mpsc::channel();
    if sender.send(Command::Windows(reply)).is_err() { return Vec::new(); }
    result.recv().unwrap_or_default()
}

pub(crate) fn on_activating(id: u64, app_id: String, host_id: u64, component: Guid,
    run_as_user: u64, background: bool, options: u32, component_ui: bool, experience: String) -> Result<(), String> {
    let sender = ACTIVE.lock().map_err(|_| "lifecycle registry poisoned")?.clone()
        .ok_or("lifecycle worker is not active")?;
    let (reply, answer) = mpsc::channel();
    sender.send(Command::Activating(Activation { id, app_id, host_id, component, run_as_user,
        background, options, component_ui, experience }, reply))
        .map_err(|_| "lifecycle thread ended")?;
    answer.recv().map_err(|_| "lifecycle thread ended")?
}

pub(crate) fn on_window_added(window_id: u32, host_id: u64, visible: bool) -> Result<(u32, Guid), String> {
    let sender = ACTIVE.lock().map_err(|_| "lifecycle registry poisoned")?.clone()
        .ok_or("lifecycle worker is not active")?;
    let (reply, answer) = mpsc::channel();
    sender.send(Command::WindowAdded(window_id, host_id, visible, reply)).map_err(|_| "lifecycle thread ended")?;
    answer.recv().map_err(|_| "lifecycle thread ended")?
}

pub(crate) fn on_window_removed(window_id: u32) -> Result<(), String> {
    let sender = ACTIVE.lock().map_err(|_| "lifecycle registry poisoned")?.clone()
        .ok_or("lifecycle worker is not active")?;
    let (reply, answer) = mpsc::channel();
    sender.send(Command::Remove(window_id, reply)).map_err(|_| "lifecycle thread ended")?;
    answer.recv().map_err(|_| "lifecycle thread ended")?
}

pub(crate) fn on_window_visibility(window_id: u32, visible: bool) -> Result<(), String> {
    let sender = ACTIVE.lock().map_err(|_| "lifecycle registry poisoned")?.clone()
        .ok_or("lifecycle worker is not active")?;
    let (reply, answer) = mpsc::channel();
    sender.send(Command::Visibility(window_id, visible, reply)).map_err(|_| "lifecycle thread ended")?;
    answer.recv().map_err(|_| "lifecycle thread ended")?
}

pub fn shown(window_id: u32) -> Result<(), String> { on_window_visibility(window_id, true) }
pub fn hidden(window_id: u32) -> Result<(), String> { on_window_visibility(window_id, false) }
pub fn closed_by_user(window_id: u32) -> Result<(), String> { on_window_removed(window_id) }

#[repr(C)]
struct DeferralVtable {
    query: usize, add_ref: usize, release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_iids: usize, get_name: usize, get_trust: usize,
    complete: unsafe extern "system" fn(*mut c_void) -> i32,
}

// A marshaled stream owns the apartment-bound deferral until the worker consumes it.
pub(crate) struct PendingDeferral { raw: *mut c_void, marshaled: bool }
unsafe impl Send for PendingDeferral {}
impl PendingDeferral {
    pub(crate) unsafe fn from_agile(raw: *mut c_void) -> Self { Self { raw, marshaled: false } }
    pub(crate) unsafe fn from_marshaled(stream: *mut c_void) -> Self { Self { raw: stream, marshaled: true } }
}
impl Drop for PendingDeferral {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                let deferral = if self.marshaled {
                    let mut output = null_mut();
                    let hr = CoGetInterfaceAndReleaseStream(self.raw, &IID_IDEFERRAL, &mut output);
                    if hr < 0 { null_mut() } else { output }
                } else { self.raw };
                if !deferral.is_null() {
                    let vt = &**(deferral as *mut *const DeferralVtable);
                    (vt.complete)(deferral);
                    (vt.release)(deferral);
                }
            }
        }
    }
}

pub(crate) fn on_activation_requested(request_id: u64, window_id: u32, deferral: PendingDeferral) -> Result<(), String> {
    let sender = ACTIVE.lock().map_err(|_| "lifecycle registry poisoned")?.clone()
        .ok_or("lifecycle worker is not active")?;
    let (reply, answer) = mpsc::channel();
    sender.send(Command::Requested(request_id, window_id, deferral, reply)).map_err(|_| "lifecycle thread ended")?;
    answer.recv().map_err(|_| "lifecycle thread ended")?
}

pub fn set_window_listener(listener: Option<fn(&[Window])>) {
    if let Ok(mut current) = WINDOW_LISTENER.lock() { *current = listener; }
}

fn publish_windows(windows: &[Window]) {
    let listener = WINDOW_LISTENER.lock().ok().and_then(|value| *value);
    if let Some(listener) = listener {
        let _ = std::panic::catch_unwind(|| listener(windows));
    }
}

pub struct Lifecycle {
    sender: Sender<Command>,
    worker: Option<JoinHandle<()>>,
}

impl Lifecycle {
    pub fn start(_: &Api) -> Result<Self, String> {
        Self::start_with_recovery(false)
    }

    fn start_with_recovery(end_restored: bool) -> Result<Self, String> {
        let (sender, commands) = mpsc::channel();
        {
            let mut active = HAM_SENDER.lock().map_err(|_| "HAM callback registry poisoned")?;
            if active.is_some() { return Err("lifecycle worker already active".into()); }
            *active = Some(sender.clone());
        }
        let (ready_sender, ready_receiver) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("shell-lifecycle".into())
            .spawn(move || worker(commands, ready_sender, end_restored))
            .map_err(|e| { if let Ok(mut ham) = HAM_SENDER.lock() { *ham = None; } format!("lifecycle thread: {e}") })?;
        let result = match ready_receiver.recv() {
            Ok(result) => result,
            Err(_) => {
                if let Ok(mut ham) = HAM_SENDER.lock() { *ham = None; }
                let _ = worker.join();
                return Err("lifecycle thread ended during startup".into());
            }
        };
        match result {
            Ok(()) => {
                let Ok(mut active) = ACTIVE.lock() else {
                    if let Ok(mut ham) = HAM_SENDER.lock() { *ham = None; }
                    let _ = sender.send(Command::End);
                    let _ = worker.join();
                    return Err("lifecycle registry poisoned".into());
                };
                if active.is_some() {
                    if let Ok(mut ham) = HAM_SENDER.lock() { *ham = None; }
                    let _ = sender.send(Command::End);
                    let _ = worker.join();
                    return Err("lifecycle worker already active".into());
                }
                *active = Some(sender.clone());
                Ok(Self { sender, worker: Some(worker) })
            }
            Err(error) => {
                if let Ok(mut ham) = HAM_SENDER.lock() { *ham = None; }
                let _ = worker.join();
                Err(error)
            }
        }
    }

    pub fn attach(&self, window: Window) -> Result<(), String> {
        let (reply, result) = mpsc::channel();
        self.sender.send(Command::Attach(window, reply)).map_err(|_| "lifecycle thread ended".to_string())?;
        result.recv().map_err(|_| "lifecycle thread ended".to_string())?
    }

    pub fn activity_started(&self, activation_id: u64) -> Result<(), String> {
        let (reply, result) = mpsc::channel();
        self.sender.send(Command::Started(activation_id, reply)).map_err(|_| "lifecycle thread ended".to_string())?;
        result.recv().map_err(|_| "lifecycle thread ended".to_string())?
    }

    pub fn visibility(&self, window_id: u32, visible: bool) -> Result<(), String> {
        let (reply, result) = mpsc::channel();
        self.sender.send(Command::Visibility(window_id, visible, reply)).map_err(|_| "lifecycle thread ended".to_string())?;
        result.recv().map_err(|_| "lifecycle thread ended".to_string())?
    }

    pub fn windows(&self) -> Vec<Window> {
        let (reply, result) = mpsc::channel();
        if self.sender.send(Command::Windows(reply)).is_err() {
            return Vec::new();
        }
        result.recv().unwrap_or_default()
    }

    pub fn remove(&self, window_id: u32) -> Result<(), String> {
        let (reply, result) = mpsc::channel();
        self.sender.send(Command::Remove(window_id, reply)).map_err(|_| "lifecycle thread ended".to_string())?;
        result.recv().map_err(|_| "lifecycle thread ended".to_string())?
    }
}

impl Drop for Lifecycle {
    fn drop(&mut self) {
        if let Ok(mut active) = ACTIVE.lock() { *active = None; }
        if let Ok(mut ham) = HAM_SENDER.lock() { *ham = None; }
        let _ = self.sender.send(Command::End);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn worker(commands: Receiver<Command>, ready: Sender<Result<(), String>>, end_restored: bool) {
    // The callback can arrive on an RPC thread before Connect returns.
    // The sender is installed by Lifecycle::start before this worker starts.
    let setup = WorkerSetup::new(end_restored);
    let mut setup = match setup {
        Ok(setup) => {
            let _ = ready.send(Ok(()));
            setup
        }
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let mut windows: Vec<Window> = Vec::new();
    let mut activities: HashMap<u64, Activity> = HashMap::new();
    let mut next_context_id = 1u32;
    for restored in std::mem::take(&mut setup.restored) {
        next_context_id = next_context_id.max(restored.context_id.saturating_add(1));
        windows.push(Window { activation_id: restored.activation_id, window_id: restored.window.window_id,
            app_id: restored.window.app_id.clone(), phase: if restored.started { Phase::Active } else { Phase::Hidden },
            visible: restored.window.visible });
        activities.insert(restored.activation_id, Activity { handle: restored.handle, host_id: restored.window.host_id,
            context_id: restored.context_id, app_id: restored.window.app_id.clone(), started: restored.started,
            experience: String::new(), component: Guid::default(), pending: Vec::new(), completion: None,
            name: restored.name, recovered: true,
            deadline: Instant::now() + Duration::from_secs(40) });
    }
    loop {
        let command = match commands.recv_timeout(Duration::from_millis(100)) {
            Ok(command) => command,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let expired: Vec<u64> = activities.iter().filter(|(_, activity)| !activity.started
                    && activity.completion.is_some() && activity.deadline <= Instant::now())
                    .map(|(&id, _)| id).collect();
                for id in expired {
                    if let Some(mut activity) = activities.remove(&id) {
                        if let Some(reply) = activity.completion.take() {
                            let _ = reply.send(Err("HAM did not start the activity within 40 seconds".into()));
                        }
                        let _ = setup.close_activity(activity.handle);
                    }
                }
                continue;
            }
        };
        let mut changed = true;
        crate::trace(|| match &command {
            Command::Activating(r, _) => format!("activating options={:#x} background={} component={}", r.options, r.background, r.component_ui),
            Command::Attach(..) => "attach".into(),
            Command::WindowAdded(_, _, visible, _) => format!("window added visible={visible}"),
            Command::Requested(..) => "activation requested".into(),
            Command::Started(..) => "started".into(),
            Command::Visibility(_, visible, _) => format!("visibility {visible}"),
            Command::Remove(..) => "remove".into(),
            Command::Ham(message) => format!("ham kind {}", message.kind),
            Command::HamState(_) => "ham state".into(),
            Command::Windows(_) => "windows".into(),
            Command::End => "end".into(),
        });
        match command {
            Command::Activating(request, reply) => {
                let mut reply = Some(reply);
                let can_reuse = request.options & 0x5020_0000 == 0 && !request.background && !request.component_ui
                    && activities.values().any(|activity| activity.host_id == request.host_id
                        && activity.app_id == request.app_id && activity.experience == request.experience
                        && activity.started);
                let result = if activities.contains_key(&request.id) || can_reuse { Ok(()) } else {
                    match same_user_context(request.run_as_user) {
                        Ok(true) => {
                            if next_context_id == u32::MAX {
                                if let Some(reply) = reply.take() { let _ = reply.send(Err("context ID space is exhausted".into())); }
                                continue;
                            }
                            let context_id = next_context_id;
                            next_context_id += 1;
                            match setup.create_activity(&request.app_id, context_id, request.id,
                                request.host_id, request.component, request.background) {
                                Ok(handle) => match setup.start_activity(handle) {
                                    Ok(()) => {
                                        activities.insert(request.id, Activity { handle, host_id: request.host_id,
                                            context_id, app_id: request.app_id, component: request.component,
                                            started: false, pending: Vec::new(),
                                            experience: request.experience,
                                            name: activity_name(context_id, request.background),
                                            recovered: false,
                                            completion: reply.take(), deadline: Instant::now() + Duration::from_secs(40) });
                                        Ok(())
                                    }
                                    Err(error) => { let _ = setup.close_activity(handle); Err(error) }
                                },
                                Err(error) => Err(error),
                            }
                        }
                        Ok(false) => Err("activation belongs to another user".into()),
                        Err(error) => Err(error),
                    }
                };
                if let Some(reply) = reply { let _ = reply.send(result); }
            }
            Command::Attach(window, reply) => {
                let result = if windows.iter().any(|item| item.window_id == window.window_id) {
                    Err("duplicate WindowId".into())
                } else if windows
                    .iter()
                    .any(|item| item.activation_id == window.activation_id && item.app_id != window.app_id)
                {
                    Err("activation ID belongs to another app".into())
                } else {
                    if !activities.contains_key(&window.activation_id) {
                        let _ = reply.send(Err("window has no activation context".into()));
                        continue;
                    }
                    windows.push(window);
                    Ok(())
                };
                let _ = reply.send(result);
            }
            Command::WindowAdded(window_id, host_id, visible, reply) => {
                let candidate = activities.iter()
                    .filter(|(&id, activity)| activity.host_id == host_id
                        && !windows.iter().any(|window| window.activation_id == id))
                    .min_by_key(|(_, activity)| activity.context_id)
                    .map(|(&id, _)| id);
                let result = if let Some(window) = windows.iter().find(|window| window.window_id == window_id) {
                    activities.get(&window.activation_id)
                        .map(|activity| (activity.context_id, activity.component))
                        .ok_or_else(|| "window activity ended".into())
                } else if let Some(id) = candidate {
                    let activity = &activities[&id];
                    let started = activity.started;
                    let identity = (activity.context_id, activity.component);
                    windows.push(Window { activation_id: id, window_id, app_id: activity.app_id.clone(),
                        phase: if started { Phase::Active } else { Phase::Starting }, visible });
                    Ok(identity)
                } else {
                    Err("WindowId has no unbound host context".into())
                };
                let _ = reply.send(result);
            }
            Command::Requested(request_id, window_id, deferral, reply) => {
                let result = if let Some(window) = windows.iter().find(|window| window.window_id == window_id) {
                    if let Some(activity) = activities.get_mut(&window.activation_id) {
                        if activity.started { drop(deferral); } else { activity.pending.push((request_id, deferral)); }
                        Ok(())
                    } else { Err("window activity ended".into()) }
                } else { Err("activation request has no window context".into()) };
                let _ = reply.send(result);
            }
            Command::Started(activation_id, reply) => {
                let mut found = false;
                let mut result = Ok(());
                for window in windows.iter_mut().filter(|item| item.activation_id == activation_id) {
                    found = true;
                    match transition(window.phase, Event::ActivityStarted) {
                        Ok(phase) => window.phase = phase,
                        Err(error) => result = Err(error.into()),
                    }
                }
                if !found { result = Err("unknown activation ID".into()); }
                let _ = reply.send(result);
            }
            Command::Visibility(id, visible, reply) => {
                let result = if let Some(window) = windows.iter_mut().find(|window| window.window_id == id) {
                    match transition(window.phase, if visible { Event::Show } else { Event::Hide }) {
                        Ok(phase) => {
                            window.phase = phase;
                            window.visible = visible;
                            Ok(())
                        }
                        Err(error) => Err(error.into()),
                    }
                } else {
                    Err("unknown window".into())
                };
                if result.is_ok() {
                    if let Some(activation_id) = windows.iter().find(|window| window.window_id == id).map(|window| window.activation_id) {
                        if let Some(activity) = activities.get_mut(&activation_id) {
                            if visible && !activity.started {
                                if setup.start_activity(activity.handle).is_ok() {
                                    for window in windows.iter_mut().filter(|window| window.activation_id == activation_id) {
                                        if window.visible { window.phase = Phase::Starting; }
                                    }
                                }
                            } else if !visible && activity.started
                                && windows.iter().filter(|window| window.activation_id == activation_id).all(|window| !window.visible)
                            {
                                if setup.stop_activity(activity.handle).is_ok() { activity.started = false; }
                            }
                        }
                    }
                }
                let _ = reply.send(result);
            }
            Command::Remove(id, reply) => {
                let removed_activation = windows.iter().find(|window| window.window_id == id).map(|window| window.activation_id);
                let before = windows.len();
                windows.retain(|window| window.window_id != id);
                if let Some(activation) = removed_activation {
                    if !windows.iter().any(|window| window.activation_id == activation) {
                        if let Some(activity) = activities.remove(&activation) {
                            if activity.started { let _ = setup.stop_activity(activity.handle); }
                            let _ = setup.close_activity(activity.handle);
                        }
                    }
                }
                let _ = reply.send(if windows.len() == before { Err("unknown window".into()) } else { Ok(()) });
            }
            Command::Ham(message) => {
                if let Some(activity) = activities.get_mut(&message.context) {
                    match message.kind {
                        0 => {
                            activity.started = true;
                            if let Some(reply) = activity.completion.take() { let _ = reply.send(Ok(())); }
                            activity.pending.clear();
                            for window in windows.iter_mut().filter(|window| window.activation_id == message.context) {
                                if let Ok(phase) = transition(window.phase, Event::ActivityStarted) { window.phase = phase; }
                            }
                        }
                        1 => {
                            // A stop request may suspend the app; the window remains associated.
                            if setup.stop_activity(activity.handle).is_ok() {
                                activity.started = false;
                                if let Some(reply) = activity.completion.take() {
                                    let _ = reply.send(Err("HAM stopped the activity before start".into()));
                                }
                                activity.pending.clear();
                                for window in windows.iter_mut().filter(|window| window.activation_id == message.context) {
                                    window.phase = Phase::Hidden;
                                }
                            }
                        }
                        2 => {
                            if let Some(reply) = activity.completion.take() {
                                let _ = reply.send(Err("HAM invalidated the activity before start".into()));
                            }
                            let handle = activity.handle;
                            let _ = setup.stop_activity(handle);
                            let _ = setup.close_activity(handle);
                            activities.remove(&message.context);
                            windows.retain(|window| window.activation_id != message.context);
                        }
                        3 => { changed = false; }
                        _ => {}
                    }
                }
            }
            Command::HamState(name) => {
                if let Some((&id, activity)) = activities.iter_mut().find(|(_, activity)| activity.name.eq_ignore_ascii_case(&name)) {
                    activity.started = false;
                    if let Some(reply) = activity.completion.take() {
                        let _ = reply.send(Err("HAM reported a stopped activity".into()));
                    }
                    activity.pending.clear();
                    for window in windows.iter_mut().filter(|window| window.activation_id == id) {
                        window.phase = Phase::Hidden;
                    }
                }
            }
            Command::Windows(reply) => {
                changed = false;
                let _ = reply.send(windows.clone());
            }
            Command::End => break,
        }
        if changed { publish_windows(&windows); }
    }
    for activity in activities.values() {
        if !activity.recovered {
            let _ = setup.stop_activity(activity.handle);
            let _ = setup.close_activity(activity.handle);
        }
    }
    setup.disconnect();
}

struct Activity {
    handle: *mut c_void, host_id: u64, context_id: u32, app_id: String, started: bool,
    experience: String, component: Guid,
    name: String,
    recovered: bool,
    pending: Vec<(u64, PendingDeferral)>, completion: Option<Sender<Result<(), String>>>, deadline: Instant,
}

#[derive(Clone, Copy)]
struct HamMessage {
    context: u64,
    kind: u32,
}

#[repr(C)]
struct UnknownVtable {
    query: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

struct WorkerSetup {
    core_module: Handle,
    ham_module: Handle,
    session: *mut c_void,
    connection: *mut c_void,
    state_connection: *mut c_void,
    disconnect_fn: HamDisconnect,
    create_fn: HamCreate,
    start_fn: HamStart,
    stop_fn: HamStop,
    close_fn: HamClose,
    restored: Vec<Recovered>,
    state_subscription: *mut c_void,
    state_disconnect: HamStateDisconnect,
}
struct Recovered {
    activation_id: u64,
    context_id: u32,
    window: crate::activation::ExistingWindow,
    handle: *mut c_void,
    started: bool,
    name: String,
}
fn restored_context_id(name: &str) -> Result<u32, String> {
    let marker = "\"CID\"";
    let after = name.find(marker).ok_or("restored activity has no CID")? + marker.len();
    let tail = name[after..].trim_start().strip_prefix(':').ok_or("restored CID has no value")?.trim_start();
    let tail = tail.strip_prefix('"').ok_or("restored CID is not a string")?;
    let end = tail.find('"').ok_or("restored CID has no end quote")?;
    tail[..end].parse::<u32>().map_err(|_| "restored CID is invalid".into())
}
fn restored_background(name: &str) -> Result<bool, String> {
    let marker = "\"IsBackground\"";
    let after = name.find(marker).ok_or("restored activity has no IsBackground")? + marker.len();
    let tail = name[after..].trim_start().strip_prefix(':').ok_or("restored background has no value")?.trim_start();
    if tail.starts_with("true") { Ok(true) }
    else if tail.starts_with("false") { Ok(false) }
    else { Err("restored background is invalid".into()) }
}

type CoreCreate = unsafe extern "system" fn(*mut *mut c_void) -> i32;
type HamConnect = unsafe extern "system" fn(
    unsafe extern "system" fn(*mut c_void), u32, *const u16, *mut *mut c_void, *mut u32, *mut *mut c_void,
) -> i32;
type HamCompleteRestore = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
type HamDisconnect = unsafe extern "system" fn(*mut c_void) -> i32;
type HamCreate = unsafe extern "system" fn(*mut c_void, *mut c_void, *const HostInfo, *const ActivityProperties, *mut *mut c_void) -> i32;
type HamStart = unsafe extern "system" fn(*mut c_void, *mut c_void, u32, *mut c_void) -> i32;
type HamStop = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
type HamClose = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
type HamTerminate = unsafe extern "system" fn(*mut c_void, u64, u32, u32) -> i32;
type HamAssociate = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;
type HamStateInit = unsafe extern "system" fn(*mut u32);
type HamStateConnect = unsafe extern "system" fn(
    unsafe extern "system" fn(*mut c_void, *mut c_void), *mut c_void, *const u32, *mut *mut c_void,
) -> i32;
type HamStateDisconnect = unsafe extern "system" fn(*mut c_void) -> i32;

unsafe extern "system" fn on_ham(payload: *mut c_void) {
    if payload.is_null() { return; }
    let _ = std::panic::catch_unwind(|| {
        let bytes = payload.cast::<u8>();
        let read32 = |offset| unsafe { std::ptr::read_unaligned(bytes.add(offset).cast::<u32>()) };
        let kind = read32(0x10);
        let message = HamMessage {
            context: unsafe { std::ptr::read_unaligned(bytes.add(8).cast::<u64>()) }, kind,
        };
        if let Ok(sender) = HAM_SENDER.lock() {
            if let Some(sender) = &*sender { let _ = sender.send(Command::Ham(message)); }
        }
    });
}
unsafe extern "system" fn on_ham_state(payload: *mut c_void, _: *mut c_void) {
    if payload.is_null() { return; }
    let _ = std::panic::catch_unwind(|| {
        let bytes = payload.cast::<u8>();
        let kind = unsafe { std::ptr::read_unaligned(bytes.cast::<u32>()) };
        let flags = unsafe { std::ptr::read_unaligned(bytes.add(4).cast::<u32>()) };
        if kind != 0 || flags & 0xe0 != 0x40 { return; }
        let mut units = Vec::new();
        for index in 0..64usize {
            let value = unsafe { std::ptr::read_unaligned(bytes.add(8 + index * 2).cast::<u16>()) };
            if value == 0 { break; }
            units.push(value);
        }
        if units.len() == 64 { return; }
        let Ok(name) = String::from_utf16(&units) else { return; };
        if let Ok(sender) = HAM_SENDER.lock() {
            if let Some(sender) = &*sender { let _ = sender.send(Command::HamState(name)); }
        }
    });
}

impl WorkerSetup {
    fn new(end_restored: bool) -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(null_mut(), COINIT_MULTITHREADED) };
        if hr < 0 {
            return Err(format!("CoInitializeEx: {hr:#010x}"));
        }
        match Self::initialized(end_restored) {
            Ok(value) => Ok(value),
            Err(error) => {
                unsafe { CoUninitialize() };
                Err(error)
            }
        }
    }

    fn initialized(end_restored: bool) -> Result<Self, String> {
        let core = load_system("CoreMessaging.dll")?;
        let ham = match load_system("rmclient.dll") {
            Ok(value) => value,
            Err(error) => {
                unsafe { FreeLibrary(core) };
                return Err(error);
            }
        };
        let result = (|| {
            let open: CoreCreate = unsafe { std::mem::transmute(required(core, b"CoreUIOpenExisting\0")?) };
            let create: CoreCreate = unsafe { std::mem::transmute(required(core, b"CoreUICreate\0")?) };
            let connect: HamConnect = unsafe { std::mem::transmute(required(ham, b"HamConnectToServerEx\0")?) };
            let restore: HamCompleteRestore =
                unsafe { std::mem::transmute(required(ham, b"HamCompleteActivityRestore\0")?) };
            let disconnect_fn: HamDisconnect =
                unsafe { std::mem::transmute(required(ham, b"HamDisconnectFromServer\0")?) };
            let create_fn: HamCreate = unsafe { std::mem::transmute(required(ham, b"HamCreateActivity\0")?) };
            let start_fn: HamStart = unsafe { std::mem::transmute(required(ham, b"HamStartActivityAsync\0")?) };
            let stop_fn: HamStop = unsafe { std::mem::transmute(required(ham, b"HamStopActivity\0")?) };
            let close_fn: HamClose = unsafe { std::mem::transmute(required(ham, b"HamCloseActivity\0")?) };
            let terminate_fn: HamTerminate = unsafe { std::mem::transmute(required(ham, b"HamTerminateActivityHost\0")?) };
            let associate_fn: HamAssociate = unsafe { std::mem::transmute(required(ham, b"HamAssociateActivityContext\0")?) };
            let state_init: HamStateInit = unsafe { std::mem::transmute(required(ham, b"HamInitializeStateChangeFlags\0")?) };
            let state_connect: HamStateConnect = unsafe {
                std::mem::transmute(required(ham, b"HamConnectForStateChangeNotifications\0")?)
            };
            let state_disconnect: HamStateDisconnect = unsafe {
                std::mem::transmute(required(ham, b"HamDisconnectForStateChangeNotifications\0")?)
            };
            let mut session = null_mut();
            let opened = unsafe { open(&mut session) };
            if opened < 0 || session.is_null() {
                if !session.is_null() { release(session); session = null_mut(); }
            }
            let hr = if session.is_null() { unsafe { create(&mut session) } } else { opened };
            if hr < 0 || session.is_null() {
                if !session.is_null() {
                    release(session);
                }
                return Err(format!("CoreUICreate: {hr:#010x}"));
            }
            let name: Vec<u16> = "UwpWindowLifecycleManager".encode_utf16().chain(Some(0)).collect();
            let mut records = null_mut();
            let mut count = 0;
            let mut connection = null_mut();
            let mut status = 0xc000_0140u32 as i32;
            for _ in 0..50 {
                status = unsafe { connect(on_ham, 0, name.as_ptr(), &mut records, &mut count, &mut connection) };
                if status != 0xc000_0140u32 as i32 { break; }
                if !connection.is_null() { unsafe { disconnect_fn(connection) }; }
                connection = null_mut();
                records = null_mut();
                count = 0;
                std::thread::sleep(Duration::from_millis(100));
            }
            if status < 0 || connection.is_null() {
                release(session);
                if !connection.is_null() {
                    unsafe { disconnect_fn(connection) };
                }
                return Err(format!("HamConnectToServerEx: {status:#010x}"));
            }
            let restored_records = (|| {
                if count > 4096 || (count != 0 && records.is_null()) {
                    return Err("HAM returned an invalid restored-activity array".to_string());
                }
                if count != 0 && !end_restored {
                    return Err(format!("HAM returned {count} restored activities; use --recover to reconcile them"));
                }
                let mut windows = if count == 0 { Vec::new() } else { crate::activation::existing_context_windows()? };
                let mut matched = Vec::new();
                let mut unmatched_hosts = Vec::new();
                for index in 0..count as usize {
                    let record = unsafe { *(records as *const *mut c_void).add(index) };
                    if record.is_null() { return Err("HAM returned a null restored activity".into()); }
                    let host_id = unsafe { std::ptr::read_unaligned(record as *const u64) };
                    if host_id == 0 { return Err("HAM restored activity has no host ID".into()); }
                    let mut units = Vec::new();
                    let mut terminated = false;
                    for offset in 0..64usize {
                        let unit = unsafe { std::ptr::read_unaligned((record as *const u8).add(0x10 + offset * 2).cast::<u16>()) };
                        if unit == 0 { terminated = true; break; }
                        units.push(unit);
                    }
                    if !terminated { return Err("HAM restored activity name is not terminated".into()); }
                    let json = String::from_utf16(&units).map_err(|_| "HAM restored activity name is not UTF-16")?;
                    if !json.starts_with('{') || !json.contains("\"CID\"") || !json.contains("\"IsBackground\"") {
                        return Err("HAM restored activity has an unknown name format".into());
                    }
                    let context_id = restored_context_id(&json)?;
                    if let Some(position) = windows.iter().position(|window| window.context_id == context_id
                        && window.host_id == host_id) {
                        let window = windows.remove(position);
                        let handle = unsafe { std::ptr::read_unaligned((record as *const u8).add(8).cast::<*mut c_void>()) };
                        if handle.is_null() { return Err("restored activity has no handle".into()); }
                        let flags = unsafe { std::ptr::read_unaligned((record as *const u8).add(0x90).cast::<u32>()) };
                        let activation_id = 0x8000_0000_0000_0000u64 | context_id as u64;
                        let background = restored_background(&json)?;
                        let name = format!("{}{}", if background { "BackgroundWindow" } else { "ForegroundWindow" }, json);
                        matched.push((record, Recovered { activation_id, context_id, window, handle,
                            started: flags & 1 == 0, name }));
                    } else if !unmatched_hosts.contains(&host_id) { unmatched_hosts.push(host_id); }
                }
                unmatched_hosts.retain(|host| !matched.iter().any(|(_, activity)| activity.window.host_id == *host));
                Ok((matched, unmatched_hosts))
            })();
            let (matched, unmatched_hosts) = match restored_records {
                Ok(value) => value,
                Err(error) => {
                    unsafe { disconnect_fn(connection) };
                    release(session);
                    return Err(error);
                }
            };
            for (record, activity) in &matched {
                let status = unsafe { associate_fn(connection, *record, activity.activation_id as usize as *mut c_void) };
                if status < 0 {
                    unsafe { disconnect_fn(connection) };
                    release(session);
                    return Err(format!("HamAssociateActivityContext: {status:#010x}"));
                }
            }
            let status = unsafe { restore(connection, records) };
            if status < 0 {
                unsafe { disconnect_fn(connection) };
                release(session);
                return Err(format!("HamCompleteActivityRestore: {status:#010x}"));
            }
            for host_id in unmatched_hosts {
                let status = unsafe { terminate_fn(connection, host_id, 3, 0x100) };
                if status < 0 {
                    unsafe { disconnect_fn(connection) };
                    release(session);
                    return Err(format!("HamTerminateActivityHost: {status:#010x}"));
                }
            }
            let mut state_connection = null_mut();
            let status = unsafe { connect(on_ham, 1, std::ptr::null(), null_mut(), null_mut(), &mut state_connection) };
            if status < 0 || state_connection.is_null() {
                unsafe { disconnect_fn(connection) };
                release(session);
                return Err(format!("HAM state connection: {status:#010x}"));
            }
            let mut state_flags = 0;
            unsafe { state_init(&mut state_flags) };
            state_flags |= 5;
            let mut state_subscription = null_mut();
            let status = unsafe { state_connect(on_ham_state, null_mut(), &state_flags, &mut state_subscription) };
            if status < 0 || state_subscription.is_null() {
                unsafe { disconnect_fn(state_connection); disconnect_fn(connection) };
                release(session);
                return Err(format!("HamConnectForStateChangeNotifications: {status:#010x}"));
            }
            Ok(Self { core_module: core, ham_module: ham, session, connection, state_connection, disconnect_fn,
                create_fn, start_fn, stop_fn, close_fn, restored: matched.into_iter().map(|(_, activity)| activity).collect(),
                state_subscription, state_disconnect })
        })();
        if result.is_err() {
            unsafe {
                FreeLibrary(ham);
                FreeLibrary(core);
            }
        }
        result
    }

    fn disconnect(&mut self) {
        if !self.state_subscription.is_null() {
            unsafe { (self.state_disconnect)(self.state_subscription) };
            self.state_subscription = null_mut();
        }
        if !self.state_connection.is_null() {
            unsafe { (self.disconnect_fn)(self.state_connection) };
            self.state_connection = null_mut();
        }
        if !self.connection.is_null() {
            unsafe { (self.disconnect_fn)(self.connection) };
            self.connection = null_mut();
        }
    }

    fn create_activity(&self, app_id: &str, context_id: u32, callback_id: u64, host_id: u64, component: Guid,
        background: bool) -> Result<*mut c_void, String> {
        let host = host_info(app_id, host_id, component)?;
        let properties = activity_properties(self.ham_module, context_id, background, None)?;
        let mut handle = null_mut();
        let status = unsafe { (self.create_fn)(self.connection, callback_id as usize as *mut c_void,
            &host, &properties, &mut handle) };
        if status < 0 || handle.is_null() { return Err(format!("HamCreateActivity: {status:#010x}")); }
        Ok(handle)
    }

    fn start_activity(&self, handle: *mut c_void) -> Result<(), String> {
        let status = unsafe { (self.start_fn)(self.connection, handle, 0, null_mut()) };
        if status < 0 { Err(format!("HamStartActivityAsync: {status:#010x}")) } else { Ok(()) }
    }

    fn stop_activity(&self, handle: *mut c_void) -> Result<(), String> {
        let status = unsafe { (self.stop_fn)(self.connection, handle) };
        if status < 0 { Err(format!("HamStopActivity: {status:#010x}")) } else { Ok(()) }
    }

    fn close_activity(&self, handle: *mut c_void) -> Result<(), String> {
        let status = unsafe { (self.close_fn)(self.connection, handle) };
        if status < 0 { Err(format!("HamCloseActivity: {status:#010x}")) } else { Ok(()) }
    }

}

impl Drop for WorkerSetup {
    fn drop(&mut self) {
        self.disconnect();
        if !self.session.is_null() {
            release(self.session);
        }
        unsafe {
            FreeLibrary(self.ham_module);
            FreeLibrary(self.core_module);
            CoUninitialize();
        }
    }
}

fn release(object: *mut c_void) {
    if !object.is_null() {
        unsafe {
            let vt = &**(object as *mut *const UnknownVtable);
            (vt.release)(object);
        }
    }
}

fn load_system(name: &str) -> Result<Handle, String> {
    let name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    let module = unsafe { LoadLibraryExW(name.as_ptr(), 0, LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if module == 0 {
        Err("required system library is unavailable".into())
    } else {
        Ok(module)
    }
}

fn required(module: Handle, name: &[u8]) -> Result<*mut c_void, String> {
    let address = unsafe { GetProcAddress(module, name.as_ptr()) };
    if address.is_null() {
        Err(format!("missing export {}", String::from_utf8_lossy(&name[..name.len().saturating_sub(1)])))
    } else {
        Ok(address)
    }
}

fn known_build() -> Result<bool, String> {
    let key: Vec<u16> = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion".encode_utf16().chain(Some(0)).collect();
    let value: Vec<u16> = "CurrentBuildNumber".encode_utf16().chain(Some(0)).collect();
    let mut build = [0u16; 16];
    let mut bytes = std::mem::size_of_val(&build) as u32;
    let status = unsafe {
        RegGetValueW(
            0x8000_0002u32 as i32 as isize,
            key.as_ptr(),
            value.as_ptr(),
            2,
            null_mut(),
            build.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if status != 0 {
        return Err(format!("CurrentBuildNumber: {status}"));
    }
    Ok(bytes >= 12 && String::from_utf16_lossy(&build[..5]).parse().is_ok_and(crate::known_build))
}

pub fn run(args: &[String]) -> Result<(), String> {
    let (flag, number, end_restored) = match args {
        [flag, number] => (flag, number, false),
        [flag, number, end] if end == "--recover" => (flag, number, true),
        _ => return Err("usage: activation own --seconds 1..300 [--recover]".into()),
    };
    if flag != "--seconds" {
        return Err("usage: activation own --seconds 1..300 [--recover]".into());
    }
    let seconds: u64 = number.parse().map_err(|_| "invalid seconds")?;
    if !(1..=300).contains(&seconds) {
        return Err("--seconds must be 1..300".into());
    }
    let _api = Api::new()?;
    let lifecycle = Lifecycle::start_with_recovery(end_restored)?;
    watch_activations(seconds)?;
    drop(lifecycle);
    Ok(())
}

fn watch_activations(seconds: u64) -> Result<(), String> {
    watch_windows(seconds)
}

fn watch_windows(seconds: u64) -> Result<(), String> {
    // ActivationClient and WindowInProc use the same pumping apartment in this experiment.
    crate::activation::watch_owned(seconds)
}

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
    fn CoUninitialize();
    fn CoGetInterfaceAndReleaseStream(stream: *mut c_void, iid: *const Guid, object: *mut *mut c_void) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetCurrentProcessId() -> u32;
    fn GetCurrentProcess() -> Handle;
    fn ProcessIdToSessionId(process_id: u32, session_id: *mut u32) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
    fn LoadLibraryExW(name: *const u16, file: Handle, flags: u32) -> Handle;
    fn FreeLibrary(module: Handle) -> i32;
    fn GetProcAddress(module: Handle, name: *const u8) -> *mut c_void;
}
#[link(name = "kernelbase", kind = "raw-dylib")]
extern "system" {
    fn ParseApplicationUserModelId(app_id: *const u16, family_len: *mut u32, family: *mut u16,
        relative_len: *mut u32, relative: *mut u16) -> i32;
    fn GetPackagesByPackageFamily(family: *const u16, count: *mut u32, names: *mut *mut u16,
        chars: *mut u32, buffer: *mut u16) -> i32;
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetShellWindow() -> isize;
    fn GetWindowThreadProcessId(window: isize, pid: *mut u32) -> u32;
}
#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    fn RtlCopySid(destination_length: u32, destination: *mut c_void, source: *const c_void) -> i32;
}
#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
    fn GetTokenInformation(token: Handle, class: u32, data: *mut c_void, size: u32, returned: *mut u32) -> i32;
    fn GetLengthSid(sid: *const c_void) -> u32;
    fn IsValidSid(sid: *const c_void) -> i32;
    fn EqualSid(a: *const c_void, b: *const c_void) -> i32;
    fn RegGetValueW(
        root: isize,
        key: *const u16,
        value: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut c_void,
        bytes: *mut u32,
    ) -> i32;
}
