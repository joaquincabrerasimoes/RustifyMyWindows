// Optional bridge to HeadsetControl (github.com/Sapd/HeadsetControl).
// Only the battery is asked (`-b -o json`). The settings of a headset the original could change aren't here: this
// plugin only reads.
use crate::devices::PollContext;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{clamp100, sleep_ms, tick_ms};
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};
use std::thread;

const HANDLE_FLAG_INHERIT: u32 = 1;
const STARTF_USESTDHANDLES: u32 = 0x100;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const WAIT_OBJECT_0: u32 = 0;

#[repr(C)]
struct SecurityAttributes {
    length: u32,
    security_descriptor: *mut c_void,
    inherit_handle: i32,
}

#[repr(C)]
struct StartupInfoW {
    cb: u32,
    reserved: *mut u16,
    desktop: *mut u16,
    title: *mut u16,
    x: u32,
    y: u32,
    x_size: u32,
    y_size: u32,
    x_count_chars: u32,
    y_count_chars: u32,
    fill_attribute: u32,
    flags: u32,
    show_window: u16,
    reserved2_size: u16,
    reserved2: *mut u8,
    std_input: isize,
    std_output: isize,
    std_error: isize,
}

#[repr(C)]
#[derive(Default)]
struct ProcessInformation {
    process: isize,
    thread: isize,
    process_id: u32,
    thread_id: u32,
}

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    #[link_name = "GetEnvironmentVariableW"]
    fn get_environment_variable(name: *const u16, buffer: *mut u16, size: u32) -> u32;
    #[link_name = "CreatePipe"]
    fn create_pipe(
        read: *mut isize,
        write: *mut isize,
        attributes: *const SecurityAttributes,
        size: u32,
    ) -> i32;
    #[link_name = "SetHandleInformation"]
    fn set_handle_information(handle: isize, mask: u32, flags: u32) -> i32;
    #[link_name = "CreateProcessW"]
    fn create_process(
        application: *const u16,
        command_line: *mut u16,
        process_attributes: *const SecurityAttributes,
        thread_attributes: *const SecurityAttributes,
        inherit_handles: i32,
        creation_flags: u32,
        environment: *const c_void,
        directory: *const u16,
        startup: *const StartupInfoW,
        process_info: *mut ProcessInformation,
    ) -> i32;
    #[link_name = "PeekNamedPipe"]
    fn peek_named_pipe(
        pipe: isize,
        buffer: *mut c_void,
        buffer_size: u32,
        bytes_read: *mut u32,
        available: *mut u32,
        bytes_left: *mut u32,
    ) -> i32;
    #[link_name = "ReadFile"]
    fn read_file(
        file: isize,
        buffer: *mut c_void,
        count: u32,
        read: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
    #[link_name = "TerminateProcess"]
    fn terminate_process(process: isize, exit_code: u32) -> i32;
    #[link_name = "WaitForSingleObject"]
    fn wait_for_single_object(handle: isize, milliseconds: u32) -> u32;
    #[link_name = "GetExitCodeProcess"]
    fn get_exit_code_process(process: isize, code: *mut u32) -> i32;
    #[link_name = "CloseHandle"]
    fn close_handle(handle: isize) -> i32;
}


fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Only from where installing needs administrator rights: never from PATH or the current folder.
fn find_exe() -> Option<String> {
    ["ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .map(|dir| format!("{dir}\\HeadsetControl\\headsetcontrol.exe"))
        .find(|path| std::path::Path::new(path).is_file())
}

fn exe() -> Option<&'static str> {
    static EXE: OnceLock<Option<String>> = OnceLock::new();
    EXE.get_or_init(find_exe).as_deref()
}

fn test_device() -> bool {
    let mut buffer = [0u16; 8];
    unsafe {
        get_environment_variable(
            wide("WB_HSC_TEST_DEVICE").as_ptr(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
        ) != 0
    }
}

fn battery_command() -> Option<String> {
    let mut command = format!("\"{}\" -b -o json --timeout 1500", exe()?);
    if test_device() {
        command.push_str(" --test-device");
    }
    Some(command)
}

fn run(command: &str, timeout_ms: u64) -> (Vec<u8>, i32) {
    let attributes = SecurityAttributes {
        length: std::mem::size_of::<SecurityAttributes>() as u32,
        security_descriptor: std::ptr::null_mut(),
        inherit_handle: 1,
    };
    let mut read = 0isize;
    let mut write = 0isize;
    if unsafe { create_pipe(&mut read, &mut write, &attributes, 0) } == 0 {
        return (Vec::new(), -1);
    }
    unsafe {
        set_handle_information(read, HANDLE_FLAG_INHERIT, 0);
    }

    let startup = StartupInfoW {
        cb: std::mem::size_of::<StartupInfoW>() as u32,
        reserved: std::ptr::null_mut(),
        desktop: std::ptr::null_mut(),
        title: std::ptr::null_mut(),
        x: 0,
        y: 0,
        x_size: 0,
        y_size: 0,
        x_count_chars: 0,
        y_count_chars: 0,
        fill_attribute: 0,
        flags: STARTF_USESTDHANDLES,
        show_window: 0,
        reserved2_size: 0,
        reserved2: std::ptr::null_mut(),
        std_input: 0,
        std_output: write,
        std_error: write,
    };
    let mut process = ProcessInformation::default();
    let mut command_line = wide(command);
    let started = unsafe {
        create_process(
            std::ptr::null(),
            command_line.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
            CREATE_NO_WINDOW,
            std::ptr::null(),
            std::ptr::null(),
            &startup,
            &mut process,
        ) != 0
    };
    unsafe {
        close_handle(write);
    }

    let mut output = Vec::new();
    let mut exit_code = -1;
    if started {
        let deadline = tick_ms().wrapping_add(timeout_ms);
        let mut timed_out = false;
        loop {
            let mut available = 0u32;
            if unsafe {
                peek_named_pipe(
                    read,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    &mut available,
                    std::ptr::null_mut(),
                )
            } == 0
            {
                break;
            }
            if available != 0 {
                let mut buffer = [0u8; 4096];
                let mut count = 0u32;
                if unsafe {
                    read_file(
                        read,
                        buffer.as_mut_ptr().cast(),
                        buffer.len() as u32,
                        &mut count,
                        std::ptr::null_mut(),
                    )
                } == 0
                    || count == 0
                {
                    break;
                }
                let Some(bytes) = buffer.get(..count as usize) else {
                    break;
                };
                output.extend_from_slice(bytes);
                if output.len() > 1 << 20 {
                    break;
                }
                continue;
            }
            if (deadline as i64).wrapping_sub(tick_ms() as i64) <= 0 {
                unsafe {
                    terminate_process(process.process, 1);
                }
                output.clear();
                timed_out = true;
                break;
            }
            sleep_ms(20);
        }
        let mut code = 0u32;
        if !timed_out
            && unsafe { wait_for_single_object(process.process, 2000) } == WAIT_OBJECT_0
            && unsafe { get_exit_code_process(process.process, &mut code) } != 0
        {
            exit_code = code as i32;
        }
        unsafe {
            close_handle(process.thread);
            close_handle(process.process);
        }
    }
    unsafe {
        close_handle(read);
    }
    (output, exit_code)
}

enum Json {
    Null,
    Bool,
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Obj(fields) => fields.iter().find(|(name, _)| name == key).map(|(_, value)| value),
            _ => None,
        }
    }

    fn string(&self) -> Option<&str> {
        if let Self::Str(value) = self {
            Some(value)
        } else {
            None
        }
    }
}

struct Parser<'a> {
    text: &'a [u8],
    position: usize,
}

impl Parser<'_> {
    fn whitespace(&mut self) {
        while self
            .text
            .get(self.position)
            .is_some_and(|byte| matches!(*byte, b' ' | b'\n' | b'\r' | b'\t'))
        {
            self.position += 1;
        }
    }

    fn string(&mut self) -> Option<String> {
        if self.text.get(self.position) != Some(&b'"') {
            return None;
        }
        self.position += 1;
        let mut result = Vec::new();
        while let Some(&byte) = self.text.get(self.position) {
            self.position += 1;
            if byte == b'"' {
                return String::from_utf8(result).ok();
            }
            if byte == b'\\' {
                let escaped = *self.text.get(self.position)?;
                self.position += 1;
                match escaped {
                    b'n' => result.push(b'\n'),
                    b't' => result.push(b'\t'),
                    b'u' => {
                        self.position = self.position.saturating_add(4).min(self.text.len());
                        result.push(b'?');
                    }
                    other => result.push(other),
                }
            } else {
                result.push(byte);
            }
        }
        None
    }

    fn parse(&mut self, depth: usize) -> Option<Json> {
        if depth > 32 {
            return None;
        }
        self.whitespace();
        match *self.text.get(self.position)? {
            b'{' => {
                self.position += 1;
                let mut fields: Vec<(String, Json)> = Vec::new();
                self.whitespace();
                if self.text.get(self.position) == Some(&b'}') {
                    self.position += 1;
                    return Some(Json::Obj(fields));
                }
                loop {
                    self.whitespace();
                    let key = self.string()?;
                    self.whitespace();
                    if self.text.get(self.position) != Some(&b':') {
                        return None;
                    }
                    self.position += 1;
                    let value = self.parse(depth + 1)?;
                    if let Some((_, old)) = fields.iter_mut().find(|(name, _)| name == &key) {
                        *old = value;
                    } else {
                        fields.push((key, value));
                    }
                    self.whitespace();
                    match self.text.get(self.position) {
                        Some(b',') => self.position += 1,
                        Some(b'}') => {
                            self.position += 1;
                            return Some(Json::Obj(fields));
                        }
                        _ => return None,
                    }
                }
            }
            b'[' => {
                self.position += 1;
                let mut values = Vec::new();
                self.whitespace();
                if self.text.get(self.position) == Some(&b']') {
                    self.position += 1;
                    return Some(Json::Arr(values));
                }
                loop {
                    values.push(self.parse(depth + 1)?);
                    self.whitespace();
                    match self.text.get(self.position) {
                        Some(b',') => self.position += 1,
                        Some(b']') => {
                            self.position += 1;
                            return Some(Json::Arr(values));
                        }
                        _ => return None,
                    }
                }
            }
            b'"' => self.string().map(Json::Str),
            b't' | b'f' | b'n' => {
                let first = *self.text.get(self.position)?;
                while self
                    .text
                    .get(self.position)
                    .is_some_and(u8::is_ascii_alphabetic)
                {
                    self.position += 1;
                }
                Some(match first {
                    b'n' => Json::Null,
                    _ => Json::Bool,
                })
            }
            _ => {
                let start = self.position;
                while self.text.get(self.position).is_some_and(|byte| {
                    matches!(*byte, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E')
                }) {
                    self.position += 1;
                }
                if start == self.position {
                    return None;
                }
                let number = std::str::from_utf8(&self.text[start..self.position])
                    .ok()?
                    .parse()
                    .ok()?;
                Some(Json::Num(number))
            }
        }
    }
}

fn hex_id(value: Option<&Json>) -> u16 {
    let Some(text) = value.and_then(Json::string) else {
        return 0;
    };
    let mut digits = text.trim_start();
    if digits.starts_with("0x") || digits.starts_with("0X") {
        digits = &digits[2..];
    }
    let mut value = 0u32;
    let mut found = false;
    for digit in digits.chars() {
        let Some(digit) = digit.to_digit(16) else {
            break;
        };
        found = true;
        value = value.saturating_mul(16).saturating_add(digit);
    }
    if found { value as u16 } else { 0 }
}

fn number(value: Option<&Json>) -> Option<f64> {
    match value {
        Some(Json::Num(number)) => Some(*number),
        _ => None,
    }
}

#[derive(Clone)]
struct HscDevice {
    vid: u16,
    pid: u16,
    status: DeviceStatus,
}

fn parse(text: &[u8]) -> Vec<HscDevice> {
    let Some(start) = text.iter().position(|byte| *byte == b'{') else {
        return Vec::new();
    };
    let mut parser = Parser {
        text,
        position: start,
    };
    let Some(root @ Json::Obj(_)) = parser.parse(0) else {
        return Vec::new();
    };
    let Some(Json::Arr(devices)) = root.get("devices") else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for device in devices {
        let (Some(vid), Some(pid), Some(battery @ Json::Obj(_))) = (
            device.get("id_vendor"),
            device.get("id_product"),
            device.get("battery"),
        ) else {
            continue;
        };
        let vid = hex_id(Some(vid));
        let pid = hex_id(Some(pid));
        let name = device
            .get("device")
            .and_then(Json::string)
            .filter(|name| !name.is_empty())
            .unwrap_or("Headset");
        let mut status = DeviceStatus::new(
            &format!("hsc:{vid:04X}:{pid:04X}"),
            name,
            "HeadsetControl",
            DeviceKind::Headset,
        );
        let battery_state = battery.get("status").and_then(Json::string).unwrap_or("");
        status.charging = battery_state == "BATTERY_CHARGING";
        status.connected = matches!(battery_state, "BATTERY_AVAILABLE" | "BATTERY_CHARGING");
        if status.connected {
            if let Some(level) = number(battery.get("level")) {
                if level >= 0.0 {
                    status.percent = Some(clamp100(level.min(100.0) as i32));
                }
            }
        }

        found.push(HscDevice {
            vid,
            pid,
            status,
        });
    }
    found
}

#[derive(Default)]
struct State {
    devices: Vec<HscDevice>,
    updated: u64,
    running: bool,
}

fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(State::default()))
}

// One headsetcontrol.exe at a time.
fn run_lock() -> &'static Mutex<()> {
    static RUN_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    RUN_LOCK.get_or_init(|| Mutex::new(()))
}

fn refresh() {
    let found = if let Some(command) = battery_command() {
        let _guard = run_lock().lock().unwrap_or_else(|poison| poison.into_inner());
        parse(&run(&command, 30_000).0)
    } else {
        Vec::new()
    };
    let mut current = state().lock().unwrap_or_else(|poison| poison.into_inner());
    current.devices = found;
    current.updated = tick_ms();
}

pub fn poll_headset_control(ctx: &mut PollContext) {
    if battery_command().is_none() {
        return;
    }
    let now = tick_ms();
    let (first, refresh_due) = {
        let mut current = state().lock().unwrap_or_else(|poison| poison.into_inner());
        let first = current.updated == 0;
        let due = !first && now.wrapping_sub(current.updated) > 50_000 && !current.running;
        if due {
            current.running = true;
        }
        (first, due)
    };
    if first {
        // The first display and --list wait for a complete battery poll.
        refresh();
    } else if refresh_due {
        if thread::Builder::new()
            .spawn(|| {
                let _ = std::panic::catch_unwind(refresh);
                state()
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .running = false;
            })
            .is_err()
        {
            state()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .running = false;
        }
    }
    let devices = state()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .devices
        .clone();
    for device in devices {
        if !ctx.is_claimed(device.vid, device.pid) {
            ctx.add(device.status, device.vid, device.pid);
        }
    }
}

// The device is always named, so a second headset is never changed by mistake.

// The receiver owns the posted Box<ApplyResult> and must reconstruct and drop it.
