//! Bluetooth and devices: Bluetooth (radio, pairing, connecting), printers, cameras,
//! mouse, keyboard, touchpad, touch, pen, AutoPlay, phones and USB.
use super::super::{catalog, engine, sysdata};
use super::*;
use crate::dialogs;
use crate::quick::winrt::{self, iid, HStr, HSTRING};
use core::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::sync::atomic::{AtomicU32, Ordering};

pub fn page(key: &str, hwnd: HWND) -> Option<Box<dyn Native>> {
    Some(match key {
        "DevicesSettings2" => Box::new(Devices::new(hwnd, Part::Main)),
        "Devices" => Box::new(Devices::new(hwnd, Part::Other)),
        "PCSystemBluetooth" => Box::new(Devices::new(hwnd, Part::Bluetooth)),
        "Printers" => Box::new(Printers::new(hwnd)),
        "CameraDevices2" => Box::new(Cameras::new(hwnd)),
        "DevicesMobileDevices" => Box::new(Phones::new(hwnd)),
        "PCSystemDeviceSettings2" => Box::new(Form::new(hwnd, mouse(), true).links(&[(tr!("Mouse pointer and touch"), tr!("Pointer size and color"), "SettingsPageEaseOfAccessMousePointer"), (tr!("Mouse keys"), tr!("Control the pointer with a keypad"), "SettingsPageEaseOfAccessMouse"), (tr!("Multiple displays"), tr!("Change how the pointer moves between displays"), "SettingsPagePCSystemDisplay")]).run(tr!("Additional mouse settings"), tr!("Pointer icons, visibility, double-click speed"), "rundll32.exe shell32.dll,Control_RunDLL main.cpl,@0")),
        "DevicesKeyboard" => Box::new(Form::new(hwnd, keyboard(), true).links(&[(tr!("Language & region keyboard options"), tr!("Advanced keyboard settings, input method"), "SettingsPageTimeRegionKeyboard"), (tr!("Accessibility keyboard"), tr!("Sticky keys, filter keys, on-screen keyboard"), "SettingsPageEaseOfAccessKeyboard"), (tr!("Text input"), tr!("Touch keyboard, emoji, suggestions"), "SettingsPagePersonalizationTextInput"), (tr!("Typing"), tr!("Spell check, autocorrect, text suggestions"), "SettingsPageTimeRegionSpelling")])),
        "DevicesTouchpad2" => {
            let has = has_touchpad();
            let f = Form::new(hwnd, if has { touchpad() } else { vec![] }, !has);
            Box::new(if has { f } else { f.intro(tr!("This PC doesn't have a precision touchpad. Other touchpads are set up with their maker's software.")).run(tr!("Additional mouse settings"), "", "rundll32.exe shell32.dll,Control_RunDLL main.cpl,@0") })
        }
        "DevicesTouchpadAdvanced2" => Box::new(Form::new(hwnd, gestures(), true).intro(tr!("Choose what each gesture does. Changes are used after you sign in again."))),
        "DevicesTouch2" => Box::new(Form::new(hwnd, touch(), unsafe { GetSystemMetrics(94 /*SM_DIGITIZER*/) } & 0x3 == 0)),
        "DevicesPenSettings2" => {
            let f = Form::new(hwnd, pen(), unsafe { GetSystemMetrics(94) } & 0xc == 0);
            Box::new(if path_exists(&expand_env("%SystemRoot%\\System32\\tabletpc.cpl")) { f.run(tr!("Pen and Touch"), tr!("Double-tap speed, press and hold time"), "rundll32.exe shell32.dll,Control_RunDLL tabletpc.cpl") } else { f })
        }
        "RadialControllerSettings2" => {
            let has = has_hid(0x01, 0x0E);
            Box::new(Form::new(hwnd, vec![], !has).intro(if has { "" } else { tr!("No wheel device (such as Surface Dial) is connected. Pair one in Bluetooth & devices to set it up.") }).links(&[("Bluetooth & devices", tr!("Add a device"), "SettingsPageDevices")]))
        }
        "PCSystemAutoPlay" => Box::new(AutoPlay { data: Load::new(hwnd, autoplay) }),
        "SystemUsb" => {
            let f = Form::new(hwnd, usb(), true);
            Box::new(if pnp(|i, _| i.starts_with("USB4\\")).is_empty() { f } else { f.links(&[(tr!("USB4 hubs and devices"), tr!("Connected USB4 domains and their details"), "@SystemUsb4Domains")]) })
        }
        "SystemUsb4Domains" => Box::new(Usb4 { list: Load::new(hwnd, usb4) }),
        _ => return None,
    })
}

/// The changes that need administrator rights.
pub fn elevated(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let ok = match a[..] {
        ["metered", v] => reg_set_dword(HKEY_LOCAL_MACHINE, DEVICE_SETUP, "CostedNetworkPolicy", (v == "1") as u32),
        ["usb-drain", v] => reg_set_dword(HKEY_LOCAL_MACHINE, USB_REMOVAL, "AttemptRecoveryFromUsbPowerDrain", (v == "1") as u32),
        ["printer-remove", name] => printer_remove(name),
        ["printer-control", name, cmd] => cmd.parse().is_ok_and(|c| printer_control(name, c)),
        ["job-control", name, job, cmd] => matches!((job.parse(), cmd.parse()), (Ok(j), Ok(c)) if job_control(name, j, c)),
        ["device", verb @ ("enable" | "disable" | "remove"), instance] => pnputil(verb, instance),
        ["protected-print", v @ ("0" | "1")] => protected_print(v == "1"),
        ["camera-default", instance, ref rest @ ..] if cameras().iter().any(|c| c.instance == instance) => match rest {
            ["reset"] => super::cameras::set_default(instance, None),
            [id, v] => matches!((id.parse(), v.parse()), (Ok(id), Ok(v)) if super::cameras::set_default(instance, Some((id, v)))),
            _ => false,
        },
        _ => return 2,
    };
    !ok as i32
}

const DEVICE_SETUP: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\DeviceSetup";
const USB_REMOVAL: &str = "SYSTEM\\CurrentControlSet\\Control\\USB\\AutomaticSurpriseRemoval";
const USB_NOTIFY: &str = "Software\\Microsoft\\Shell\\USB";
const BLUETOOTH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Bluetooth";
const TOUCHPAD: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\PrecisionTouchPad";
const MOBILITY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Mobility";
const PEN_EVENTS: &str = "Software\\Microsoft\\Wisp\\Pen\\SysEventParameters";
pub const AUTOPLAY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\AutoplayHandlers";
const WINDOWS_NT: &str = "Software\\Microsoft\\Windows NT\\CurrentVersion\\Windows";
const PACKAGES: &str = "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\Repository\\Packages";

// ------------------------------------------------------------------ FFI
#[repr(C)]
struct SpDevinfoData {
    cb: u32,
    class: GUID,
    inst: u32,
    reserved: usize,
}
#[repr(C)]
struct PropKey {
    fmtid: GUID,
    pid: u32,
}
#[repr(C)]
struct PrinterDefaults {
    datatype: *const u16,
    devmode: *const c_void,
    access: u32,
}
#[repr(C)]
struct JobInfo1 {
    id: u32,
    printer: *const u16,
    machine: *const u16,
    user: *const u16,
    document: *const u16,
    datatype: *const u16,
    status_text: *const u16,
    status: u32,
    priority: u32,
    position: u32,
    pages: u32,
    printed: u32,
    submitted: SYSTEMTIME,
}
#[link(name = "advapi32")]
extern "system" {
    fn RegEnumKeyExW(k: HKEY, i: u32, name: *mut u16, n: *mut u32, r: *mut u32, class: *mut u16, cn: *mut u32, ft: *mut FILETIME) -> i32;
}
#[link(name = "user32")]
extern "system" {
    fn SwapMouseButton(swap: BOOL) -> BOOL;
    fn GetRawInputDeviceList(list: *mut [usize; 2], n: *mut u32, size: u32) -> u32;
    fn GetRawInputDeviceInfoW(dev: usize, cmd: u32, data: *mut c_void, n: *mut u32) -> u32;
}
#[link(name = "setupapi")]
extern "system" {
    fn SetupDiGetClassDevsW(class: *const GUID, enumerator: *const u16, parent: HWND, flags: u32) -> isize;
    fn SetupDiEnumDeviceInfo(set: isize, i: u32, data: *mut SpDevinfoData) -> BOOL;
    fn SetupDiGetDeviceRegistryPropertyW(set: isize, data: *const SpDevinfoData, prop: u32, t: *mut u32, buf: *mut u8, n: u32, req: *mut u32) -> BOOL;
    fn SetupDiGetDevicePropertyW(set: isize, data: *const SpDevinfoData, key: *const PropKey, t: *mut u32, buf: *mut u8, n: u32, req: *mut u32, flags: u32) -> BOOL;
    fn SetupDiGetDeviceInstanceIdW(set: isize, data: *const SpDevinfoData, buf: *mut u16, n: u32, req: *mut u32) -> BOOL;
    fn SetupDiDestroyDeviceInfoList(set: isize) -> BOOL;
}
#[link(name = "cfgmgr32", kind = "raw-dylib")]
extern "system" {
    fn CM_Get_DevNode_Status(status: *mut u32, problem: *mut u32, inst: u32, flags: u32) -> u32;
}
#[link(name = "winspool")]
extern "system" {
    fn OpenPrinterW(name: *const u16, h: *mut HANDLE, defaults: *const PrinterDefaults) -> BOOL;
    fn ClosePrinter(h: HANDLE) -> BOOL;
    fn SetPrinterW(h: HANDLE, level: u32, data: *const u8, command: u32) -> BOOL;
    fn DeletePrinter(h: HANDLE) -> BOOL;
    fn DeletePrinterConnectionW(name: *const u16) -> BOOL;
    fn AddPrinterConnectionW(name: *const u16) -> BOOL;
    fn EnumJobsW(h: HANDLE, first: u32, n: u32, level: u32, buf: *mut u8, cb: u32, needed: *mut u32, returned: *mut u32) -> BOOL;
    fn SetJobW(h: HANDLE, job: u32, level: u32, data: *const u8, command: u32) -> BOOL;
}
#[link(name = "oleaut32")]
extern "system" {
    fn VariantClear(v: *mut c_void) -> HRESULT;
    fn OleCreatePropertyFrame(owner: HWND, x: u32, y: u32, caption: *const u16, objects: u32, unk: *const *mut c_void, pages: u32, clsids: *const GUID, lcid: u32, r: u32, r2: *mut c_void) -> HRESULT;
}

// ------------------------------------------------------------------ helpers
fn reg_set_dword(root: HKEY, key: &str, value: &str, data: u32) -> bool {
    unsafe {
        let mut k: HKEY = 0;
        if RegCreateKeyExW(root, wz(key).as_ptr(), 0, std::ptr::null(), 0, KEY_WRITE, std::ptr::null_mut(), &mut k, std::ptr::null_mut()) != 0 {
            return false;
        }
        let r = RegSetValueExW(k, wz(value).as_ptr(), 0, REG_DWORD, &data as *const u32 as *const u8, 4);
        RegCloseKey(k);
        r == 0
    }
}
pub fn reg_keys(root: HKEY, key: &str) -> Vec<String> {
    let mut v = vec![];
    unsafe {
        let mut k: HKEY = 0;
        if RegOpenKeyExW(root, wz(key).as_ptr(), 0, KEY_READ, &mut k) != 0 {
            return v;
        }
        loop {
            let mut b = [0u16; 260];
            let mut n = 260u32;
            if RegEnumKeyExW(k, v.len() as u32, b.as_mut_ptr(), &mut n, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) != 0 {
                break;
            }
            v.push(from_wz(&b));
        }
        RegCloseKey(k);
    }
    v
}
fn spi_get(action: u32) -> Option<u32> {
    let mut v = 0u32;
    (unsafe { SystemParametersInfoW(action, 0, &mut v as *mut u32 as *mut c_void, 0) } != 0).then_some(v)
}
/// Save it for the user and tell the programs.
const SAVE: u32 = 3;
fn spi_set(action: u32, param: u32, pv: usize) -> bool {
    unsafe { SystemParametersInfoW(action, param, pv as *mut c_void, SAVE) != 0 }
}
/// The newer settings take the value itself; try a pointer to it only if that is refused.
fn spi_set_checked(get: u32, v: u32) -> bool {
    (spi_set(get + 1, 0, v as usize) || spi_set(get + 1, 0, &v as *const u32 as usize)) && spi_get(get) == Some(v)
}
/// Is there an input device with this HID usage?
fn has_hid(page: u16, usage: u16) -> bool {
    unsafe {
        let mut n = 0u32;
        GetRawInputDeviceList(std::ptr::null_mut(), &mut n, 16);
        let mut v = vec![[0usize; 2]; n as usize + 8];
        let mut cap = v.len() as u32;
        let got = GetRawInputDeviceList(v.as_mut_ptr(), &mut cap, 16);
        if got == u32::MAX {
            return false;
        }
        v.iter().take(got as usize).any(|d| {
            // RID_DEVICE_INFO: size, type (2 = HID), vendor, product, version, usage page and usage
            let mut i = [32u32, 0, 0, 0, 0, 0, 0, 0];
            let mut size = 32u32;
            let r = GetRawInputDeviceInfoW(d[0], 0x2000_000b /*RIDI_DEVICEINFO*/, i.as_mut_ptr() as *mut c_void, &mut size);
            r != u32::MAX && i[1] == 2 && i[5] == page as u32 | (usage as u32) << 16
        })
    }
}
fn computer_name() -> String {
    let mut b = [0u16; 64];
    let mut n = 64u32;
    unsafe { GetComputerNameW(b.as_mut_ptr(), &mut n) };
    from_wz(&b)
}
fn link(id: &str) -> Option<Hot> {
    match id.strip_prefix('@') {
        Some(key) => Some(go(key)),
        None => engine::page_by_id(id).map(go),
    }
}
fn run(hwnd: HWND, line: String) {
    catalog::run(hwnd, &Action::Run(line));
}
/// Run a WinRT job in a multithreaded apartment, where waiting for it is fine.
pub(super) fn mta<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    std::thread::spawn(move || {
        unsafe { CoInitializeEx(std::ptr::null_mut(), 0) };
        f()
    })
    .join()
    .ok()
}

/// What went wrong with the last change, shown at the top of the page.
#[derive(Clone, Default)]
struct Note(Arc<Mutex<String>>);
impl Note {
    fn set(&self, s: &str) {
        *self.0.lock().unwrap() = s.to_string();
    }
    fn check(&self, ok: bool, s: &str) {
        self.set(if ok { "" } else { s });
    }
    fn draw(&self, p: &mut Pen) {
        let s = self.0.lock().unwrap().clone();
        p.para(&s, p.t.danger);
    }
}

// ------------------------------------------------------------------ pages that are a list of settings
enum Kind {
    Switch,
    Pick(&'static [(&'static str, i64)]),
    /// lowest, highest, step
    Range(i64, i64, i64),
}
struct Opt {
    /// The setting of settings.txt it stands for.
    id: &'static str,
    sec: &'static str,
    name: &'static str,
    desc: &'static str,
    level: i32,
    kind: Kind,
    /// None: this PC doesn't have it.
    get: Box<dyn Fn() -> Option<i64> + Send + Sync>,
    set: Box<dyn Fn(i64) -> bool + Send + Sync>,
}
fn opt(id: &'static str, sec: &'static str, name: &'static str, desc: &'static str, kind: Kind, get: impl Fn() -> Option<i64> + Send + Sync + 'static, set: impl Fn(i64) -> bool + Send + Sync + 'static) -> Opt {
    Opt { id, sec, name, desc, level: 0, kind, get: Box::new(get), set: Box::new(set) }
}
/// A DWORD under HKEY_CURRENT_USER.
fn reg_opt(id: &'static str, sec: &'static str, name: &'static str, desc: &'static str, kind: Kind, (key, value, default): (&'static str, &'static str, i64)) -> Opt {
    opt(id, sec, name, desc, kind, move || Some(reg_get_dword(HKEY_CURRENT_USER, key, value).map_or(default, |v| v as i64)), move |v| reg_set_dword(HKEY_CURRENT_USER, key, value, v as u32))
}
impl Opt {
    fn child(mut self) -> Opt {
        self.level = 1;
        self
    }
}

/// Ids below this are the index of an option.
const FORM_END: u32 = 500;
struct Form {
    opts: Arc<Vec<Opt>>,
    vals: Load<Vec<Option<i64>>>,
    note: Note,
    replaces: bool,
    intro: &'static str,
    links: Vec<(String, String, Hot)>,
}
impl Form {
    fn new(hwnd: HWND, opts: Vec<Opt>, replaces: bool) -> Form {
        let opts = Arc::new(opts);
        let o = opts.clone();
        Form { opts, vals: Load::new(hwnd, move || o.iter().map(|o| (o.get)()).collect()), note: Note::default(), replaces, intro: "", links: vec![] }
    }
    fn intro(mut self, s: &'static str) -> Form {
        self.intro = s;
        self
    }
    fn links(mut self, l: &[(&str, &str, &str)]) -> Form {
        self.links.extend(l.iter().filter_map(|(n, d, id)| Some((n.to_string(), d.to_string(), link(id)?))));
        self
    }
    fn run(mut self, name: &str, desc: &str, line: &str) -> Form {
        self.links.push((name.into(), desc.into(), Hot::Act(Action::Run(line.into()))));
        self
    }
    fn change(&self, i: usize, v: i64, hwnd: HWND) {
        if let Some(x) = self.vals.get().as_mut().and_then(|l| l.get_mut(i)) {
            *x = Some(v);
        }
        let (o, note) = (self.opts.clone(), self.note.clone());
        self.vals.again(hwnd, move || {
            note.check((o[i].set)(v), &format!("Couldn't change \"{}\".", o[i].name));
            o.iter().map(|o| (o.get)()).collect()
        });
        invalidate(hwnd);
    }
}
impl Native for Form {
    fn draw(&self, p: &mut Pen) {
        p.para(self.intro, p.t.dim);
        self.note.draw(p);
        let vals = self.vals.get();
        let Some(vals) = vals.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        let mut sec = "";
        for (i, (o, v)) in self.opts.iter().zip(vals).enumerate() {
            let Some(v) = *v else { continue };
            if o.sec != sec {
                sec = o.sec;
                p.section(sec);
            }
            let ctl = match o.kind {
                Kind::Switch => Ctl::Switch(v != 0),
                Kind::Pick(c) => Ctl::Combo(c.iter().find(|c| c.1 == v).map_or(tr!("Custom"), |c| c.0).into()),
                Kind::Range(lo, hi, _) => Ctl::Slider(v as f64, lo as f64, hi as f64),
            };
            p.native_row(o.name, o.desc, o.level, ctl, true, i as u32);
        }
        if self.replaces && !self.links.is_empty() {
            p.section(tr!("Related settings"));
        }
        for (n, d, h) in &self.links {
            p.nav_row(n, d, 0, h.clone());
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let i = id as usize;
        let Some(o) = self.opts.get(i) else { return };
        let Some(v) = self.vals.get().as_ref().and_then(|v| v.get(i).copied().flatten()) else { return };
        match o.kind {
            Kind::Switch => self.change(i, (v == 0) as i64, hwnd),
            Kind::Pick(c) => {
                let names: Vec<String> = c.iter().map(|c| c.0.to_string()).collect();
                if let Some(n) = choose(hwnd, x, y, &names, c.iter().position(|c| c.1 == v)) {
                    self.change(i, c[n].1, hwnd);
                }
            }
            Kind::Range(..) => {}
        }
    }
    fn slide(&mut self, id: u32, f: f64, hwnd: HWND) {
        if let Some(Kind::Range(lo, hi, step)) = self.opts.get(id as usize).map(|o| &o.kind) {
            let v = lo + ((f * (hi - lo) as f64 / *step as f64).round() as i64) * step;
            self.change(id as usize, v.clamp(*lo, *hi), hwnd);
        }
    }
    fn hides(&self, id: &str) -> bool {
        self.opts.iter().any(|o| o.id == id)
    }
    fn replaces(&self) -> bool {
        self.replaces
    }
}

// ------------------------------------------------------------------ mouse and keyboard
fn mouse() -> Vec<Opt> {
    const MOUSE: &str = "Control Panel\\Mouse";
    let accel = || {
        let mut m = [0i32; 3];
        (unsafe { SystemParametersInfoW(0x3 /*SPI_GETMOUSE*/, 0, m.as_mut_ptr() as *mut c_void, 0) } != 0).then_some(m[2] as i64)
    };
    vec![
        opt("", "", tr!("Primary mouse button"), "", Kind::Pick(&[("Left", 0), ("Right", 1)]), || Some((unsafe { GetSystemMetrics(23 /*SM_SWAPBUTTON*/) } != 0) as i64), |v| {
            unsafe { SwapMouseButton(v as i32) };
            spi_set(0x21 /*SPI_SETMOUSEBUTTONSWAP*/, v as u32, 0)
        }),
        opt("", "", tr!("Mouse pointer speed"), "", Kind::Range(1, 20, 1), || spi_get(0x70 /*SPI_GETMOUSESPEED*/).map(i64::from), |v| spi_set(0x71, 0, v as usize)),
        opt("", "", tr!("Enhance pointer precision"), tr!("Moves the pointer farther when you move the mouse faster"), Kind::Switch, accel, |v| {
            let m: [i32; 3] = if v != 0 { [6, 10, 1] } else { [0, 0, 0] };
            spi_set(0x4 /*SPI_SETMOUSE*/, 0, m.as_ptr() as usize)
        }),
        opt("", tr!("Scrolling"), tr!("Roll the mouse wheel to scroll"), "", Kind::Pick(&[("Multiple lines at a time", 0), ("One screen at a time", 1)]), || spi_get(0x68 /*SPI_GETWHEELSCROLLLINES*/).map(|v| (v == u32::MAX) as i64), |v| spi_set(0x69, if v != 0 { u32::MAX } else { 3 }, 0)),
        opt("", tr!("Scrolling"), tr!("Lines to scroll at a time"), "", Kind::Range(1, 100, 1), || spi_get(0x68).filter(|&v| v != u32::MAX).map(|v| v.min(100) as i64), |v| spi_set(0x69, v as u32, 0)),
        opt("", tr!("Scrolling"), tr!("Characters to scroll sideways at a time"), tr!("When the wheel is tilted"), Kind::Range(1, 100, 1), || spi_get(0x6C /*SPI_GETWHEELSCROLLCHARS*/).map(|v| v.min(100) as i64), |v| spi_set(0x6D, v as u32, 0)),
        opt("", tr!("Scrolling"), tr!("Scroll inactive windows when hovering over them"), "", Kind::Switch, || spi_get(0x201C /*SPI_GETMOUSEWHEELROUTING*/).map(|v| (v == 2) as i64), |v| spi_set_checked(0x201C, if v != 0 { 2 } else { 0 })),
        reg_opt("", tr!("Scrolling"), tr!("Scrolling direction"), tr!("Used after you sign in again"), Kind::Pick(&[("Down motion scrolls down", 0), ("Down motion scrolls up", 1)]), (MOUSE, "ReverseMouseWheelDirection", 0)),
    ]
}

fn keyboard() -> Vec<Opt> {
    vec![
        opt("", "", tr!("Character repeat delay"), tr!("How long to hold a key before it repeats"), Kind::Pick(&[("Short", 0), ("Medium", 1), ("Long", 2), ("Very long", 3)]), || spi_get(0x16 /*SPI_GETKEYBOARDDELAY*/).map(i64::from), |v| spi_set(0x17, v as u32, 0)),
        opt("", "", tr!("Character repeat rate"), tr!("From slow to fast"), Kind::Range(0, 31, 1), || spi_get(0xA /*SPI_GETKEYBOARDSPEED*/).map(i64::from), |v| spi_set(0xB, v as u32, 0)),
        reg_opt("", tr!("Shortcuts and hotkeys"), tr!("Use the Print screen key to open screen capture"), tr!("When Windows' own shell is running"), Kind::Switch, ("Control Panel\\Keyboard", "PrintScreenKeyForSnippingEnabled", 1)),
    ]
}

// ------------------------------------------------------------------ touchpad
/// TOUCHPAD_PARAMETERS_V1 (Windows 11 24H2).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct TouchpadParams {
    version: u32,
    contacts: u32,
    legacy: u32,
    /// 0 present, 2 mouse present, 3 enabled, 5 feedback supported, 6 click force supported
    status: u32,
    /// 0 stays on with a mouse, 1 feedback, 2 tap, 3 tap and drag, 4 two finger tap, 5 right-click zone, 6 mouse acceleration, 7 pan, 8 zoom, 9 reversed
    flags: u32,
    sensitivity: u32,
    speed: u32,
    intensity: u32,
    click_force: u32,
    zone: [u32; 2],
}
fn touchpad_get() -> Option<TouchpadParams> {
    let mut t = TouchpadParams { version: 1, ..Default::default() };
    let n = std::mem::size_of::<TouchpadParams>() as u32;
    (unsafe { SystemParametersInfoW(0xAE /*SPI_GETTOUCHPADPARAMETERS*/, n, &mut t as *mut _ as *mut c_void, 0) } != 0).then_some(t)
}
fn has_touchpad() -> bool {
    match touchpad_get() {
        Some(t) => t.status & 1 != 0,
        None => has_hid(0x0D, 0x05),
    }
}
/// Change it through the API, or in the registry on a Windows without it.
fn touchpad_set(value: &str, v: u32, f: impl Fn(&mut TouchpadParams)) -> bool {
    match touchpad_get() {
        Some(mut t) => {
            f(&mut t);
            spi_set(0xAF, std::mem::size_of::<TouchpadParams>() as u32, &t as *const _ as usize)
        }
        None => reg_set_dword(HKEY_CURRENT_USER, TOUCHPAD, value, v),
    }
}
fn touchpad_flag(id: &'static str, sec: &'static str, name: &'static str, bit: u32, value: &'static str) -> Opt {
    opt(
        id,
        sec,
        name,
        "",
        Kind::Switch,
        move || {
            let t = touchpad_get();
            if bit == 1 && t.is_none_or(|t| t.status & 1 << 5 == 0) {
                return None;
            }
            Some(t.map_or_else(|| reg_get_dword(HKEY_CURRENT_USER, TOUCHPAD, value).is_none_or(|v| v != 0), |t| t.flags & 1 << bit != 0) as i64)
        },
        move |v| touchpad_set(value, v as u32, |t| t.flags = t.flags & !(1 << bit) | (v as u32) << bit),
    )
}

const CUSTOM: i64 = 0xFFFF;
const TAPS: &[(&str, i64)] = &[("Nothing", 0), ("Open search", 1), ("Notification center", 2), ("Play/pause", 3), ("Middle mouse button", 4)];
const SWIPES: &[(&str, i64)] = &[("Nothing", 0), ("Switch apps and show desktop", 1), ("Switch desktops and show desktop", 2), ("Change audio and volume", 3)];
const AFTER_SIGN_IN: &str = "Used after you sign in again";

fn touchpad() -> Vec<Opt> {
    const TAP: &str = "Taps";
    const SCROLL: &str = "Scroll & zoom";
    let mut v = vec![
        touchpad_flag("SystemSettings_Input_Touch_LeaveOnWithMouse", "", "Leave touchpad on when a mouse is connected", 0, "LeaveOnWithMouse"),
        opt("SystemSettings_Input_Touch_CursorSpeed", "", tr!("Cursor speed"), "", Kind::Range(1, 20, 1), || Some(touchpad_get().map_or_else(|| reg_get_dword(HKEY_CURRENT_USER, TOUCHPAD, "CursorSpeed").unwrap_or(10), |t| t.speed) as i64), |v| touchpad_set("CursorSpeed", v as u32, |t| t.speed = v as u32)),
        opt("SystemSettings_Input_Touch_ClickForce", "", tr!("Click force"), tr!("How hard to press"), Kind::Pick(&[("Light", 100), ("Medium", 50), ("Heavy", 0)]), || touchpad_get().filter(|t| t.status & 1 << 6 != 0).map(|t| t.click_force as i64), |v| touchpad_set("ClickForceSensitivity", v as u32, |t| t.click_force = v as u32)),
        touchpad_flag("SystemSettings_Input_Touch_HapticClick", "", "Touchpad feedback", 1, "FeedbackEnabled"),
        opt("SystemSettings_Input_Touch_HapticClickIntensity", "", tr!("Intensity"), "", Kind::Range(0, 100, 25), || touchpad_get().filter(|t| t.status & 1 << 5 != 0 && t.flags & 2 != 0).map(|t| t.intensity as i64), |v| touchpad_set("FeedbackIntensity", v as u32, |t| t.intensity = v as u32)).child(),
        opt("SystemSettings_Input_Touch_SetActivationTimeout", TAP, tr!("Touchpad sensitivity"), "", Kind::Pick(&[("Most sensitive", 0), ("High sensitivity", 1), ("Medium sensitivity", 2), ("Low sensitivity", 3), ("Least sensitive", 4)]), || Some(touchpad_get().map_or_else(|| reg_get_dword(HKEY_CURRENT_USER, TOUCHPAD, "AAPThreshold").unwrap_or(2), |t| t.sensitivity) as i64), |v| touchpad_set("AAPThreshold", v as u32, |t| t.sensitivity = v as u32)),
        touchpad_flag("SystemSettings_Input_Touch_TapsEnabled", TAP, "Tap with a single finger to single-click", 2, "TapsEnabled"),
        touchpad_flag("SystemSettings_Input_Touch_TwoFingerTapEnabled", TAP, "Tap with two fingers to right-click", 4, "TwoFingerTapEnabled"),
        touchpad_flag("SystemSettings_Input_Touch_TapAndDrag", TAP, "Tap twice and drag to multi-select", 3, "TapAndDrag"),
        touchpad_flag("SystemSettings_Input_Touch_RightClickZoneEnabled", TAP, "Press the lower right corner of the touchpad to right-click", 5, "RightClickZoneEnabled"),
        touchpad_flag("SystemSettings_Input_Touch_PanEnabled", SCROLL, "Drag two fingers to scroll", 7, "PanEnabled"),
        opt("SystemSettings_Input_Touch_SetScrollDirection", SCROLL, tr!("Scrolling direction"), "", Kind::Pick(&[("Down motion scrolls up", 0), ("Down motion scrolls down", 1)]), || Some(touchpad_get().map_or_else(|| reg_get_dword(HKEY_CURRENT_USER, TOUCHPAD, "ScrollDirection").is_some_and(|v| v != 0), |t| t.flags & 1 << 9 != 0) as i64), |v| touchpad_set("ScrollDirection", v as u32, |t| t.flags = t.flags & !(1 << 9) | (v as u32) << 9)),
        touchpad_flag("SystemSettings_Input_Touch_ZoomEnabled", SCROLL, "Pinch to zoom", 8, "ZoomEnabled"),
        reg_opt("SystemSettings_Input_Touch_ThreeFingerSlideEnabled", tr!("Three-finger gestures"), tr!("Swipes"), AFTER_SIGN_IN, Kind::Pick(SWIPES), (TOUCHPAD, "ThreeFingerSlideEnabled", 1)),
        reg_opt("SystemSettings_Input_Touch_ThreeFingerTapEnabled", tr!("Three-finger gestures"), tr!("Taps"), AFTER_SIGN_IN, Kind::Pick(TAPS), (TOUCHPAD, "ThreeFingerTapEnabled", 1)),
    ];
    // some touchpads only see three fingers
    if touchpad_get().is_none_or(|t| t.contacts >= 4) {
        v.push(reg_opt("SystemSettings_Input_Touch_FourFingerSlideEnabled", tr!("Four-finger gestures"), tr!("Swipes"), AFTER_SIGN_IN, Kind::Pick(SWIPES), (TOUCHPAD, "FourFingerSlideEnabled", 2)));
        v.push(reg_opt("SystemSettings_Input_Touch_FourFingerTapEnabled", tr!("Four-finger gestures"), tr!("Taps"), AFTER_SIGN_IN, Kind::Pick(TAPS), (TOUCHPAD, "FourFingerTapEnabled", 2)));
    }
    v
}

const SWIPE_ACTIONS: &[(&str, i64)] = &[
    ("Nothing", 0), ("Switch apps", 1), ("Task view", 2), ("Show desktop", 3), ("Switch desktops", 4), ("Hide everything other than the app in focus", 5), ("Create desktop", 6), ("Remove desktop", 7),
    ("Forward navigation", 8), ("Backward navigation", 9), ("Snap window to the left", 0xA), ("Snap window to the right", 0xC), ("Maximize a window", 0xB), ("Minimize a window", 0xD),
    ("Next track", 0xE), ("Previous track", 0xF), ("Volume up", 0x10), ("Volume down", 0x11), ("Mute", 0x12),
];
const TAP_ACTIONS: &[(&str, i64)] = &[("Nothing", 0), ("Open search", 1), ("Notification center", 2), ("Play/pause", 3), ("Middle mouse button", 4), ("Mouse back button", 5), ("Mouse forward button", 6)];

/// What the directions (left, up, right, down) do in each ready-made set.
fn swipe_set(set: i64) -> [i64; 4] {
    match set {
        0 => [0, 0, 0, 0],
        2 => [4, 2, 4, 3],
        3 => [0xF, 0x10, 0xE, 0x11],
        _ => [1, 2, 1, 3],
    }
}
/// The four directions now: a ready-made set, or each its own.
fn swipes(slide: &str, names: &[&str; 4], default: i64) -> [i64; 4] {
    let get = |v: &str| reg_get_dword(HKEY_CURRENT_USER, TOUCHPAD, v).map(i64::from);
    let set = get(slide).unwrap_or(default);
    if set != CUSTOM {
        return swipe_set(set);
    }
    let d = swipe_set(default);
    std::array::from_fn(|i| get(names[i]).unwrap_or(d[i]))
}
/// The advanced gestures page: one action for each gesture.
fn gestures() -> Vec<Opt> {
    struct Hand {
        title: &'static str,
        tap: &'static str,
        custom_tap: &'static str,
        slide: &'static str,
        dirs: [&'static str; 4],
        default: i64,
    }
    const HANDS: [Hand; 2] = [
        Hand { title: "Configure three-finger gestures", tap: "ThreeFingerTapEnabled", custom_tap: "CustomThreeFingerTap", slide: "ThreeFingerSlideEnabled", dirs: ["ThreeFingerLeft", "ThreeFingerUp", "ThreeFingerRight", "ThreeFingerDown"], default: 1 },
        Hand { title: "Configure four-finger gestures", tap: "FourFingerTapEnabled", custom_tap: "CustomFourFingerTap", slide: "FourFingerSlideEnabled", dirs: ["FourFingerLeft", "FourFingerUp", "FourFingerRight", "FourFingerDown"], default: 2 },
    ];
    let three_only = touchpad_get().is_some_and(|t| t.contacts == 3);
    let mut v = vec![];
    for h in HANDS.iter().take(if three_only { 1 } else { 2 }) {
        let get = |v: &str| reg_get_dword(HKEY_CURRENT_USER, TOUCHPAD, v).map(i64::from);
        let set = |n: &str, v: i64| reg_set_dword(HKEY_CURRENT_USER, TOUCHPAD, n, v as u32);
        v.push(opt("", h.title, tr!("Taps"), "", Kind::Pick(TAP_ACTIONS), move || Some(match get(h.tap).unwrap_or(h.default) {
            CUSTOM => get(h.custom_tap).unwrap_or(h.default),
            t => t,
        }), move |x| if x <= 4 { set(h.tap, x) } else { set(h.custom_tap, x) && set(h.tap, CUSTOM) }));
        for (name, i) in [(tr!("Swipe up"), 1), (tr!("Swipe down"), 3), (tr!("Swipe left"), 0), (tr!("Swipe right"), 2)] {
            v.push(opt("", h.title, name, "", Kind::Pick(SWIPE_ACTIONS), move || Some(swipes(h.slide, &h.dirs, h.default)[i]), move |x| {
                // the other directions keep what they do in the set they were in
                let mut all = swipes(h.slide, &h.dirs, h.default);
                all[i] = x;
                h.dirs.iter().zip(all).all(|(d, a)| set(d, a)) && set(h.slide, CUSTOM)
            }));
        }
    }
    v
}

// ------------------------------------------------------------------ touch and pen
fn touch() -> Vec<Opt> {
    vec![
        reg_opt("SystemSettings_Input_Touch_GlobalTouchGestures", "", tr!("Three- and four-finger touch gestures"), tr!("Switch apps and desktops with your fingers on the screen. Used after you sign in again"), Kind::Switch, ("Control Panel\\Desktop", "TouchGestureSetting", 1)),
        reg_opt("SystemSettings_Input_Touch_PressAndHold_Enable", "", tr!("Press and hold for right-clicking"), AFTER_SIGN_IN, Kind::Switch, ("Software\\Microsoft\\Wisp\\Touch", "TouchMode_hold", 1)),
    ]
}

/// Taps and the cursor drawn under the pen.
const PEN_VISUAL: u32 = 0x201E;
fn pen_visual(id: &'static str, name: &'static str, mask: u32) -> Opt {
    opt(id, "", name, "", Kind::Switch, move || spi_get(PEN_VISUAL).map(|v| (v & mask != 0) as i64), move |v| spi_get(PEN_VISUAL).is_some_and(|old| spi_set_checked(PEN_VISUAL, if v != 0 { old | mask } else { old & !mask })))
}
fn pen() -> Vec<Opt> {
    const BUTTONS: &str = "Buttons and taps";
    vec![
        opt("SystemSettings_Devices_Pen_SetHandedness", "", tr!("Choose which hand you write with"), tr!("Menus open on the other side of your hand"), Kind::Pick(&[("Right hand", 1), ("Left hand", 0)]), || Some((unsafe { GetSystemMetrics(40 /*SM_MENUDROPALIGNMENT*/) } != 0) as i64), |v| spi_set(0x1C /*SPI_SETMENUDROPALIGNMENT*/, v as u32, 0)),
        pen_visual("SystemSettings_Devices_Pen_EnableRipple", "Show visual effects", 0x3),
        pen_visual("SystemSettings_Devices_Pen_EnablePixie", "Show cursor", 0x20),
        opt("SystemSettings_Devices_Pen_SetArbitrationType", "", tr!("Ignore touch input when I'm using my pen"), "", Kind::Switch, || spi_get(0x2020 /*SPI_GETPENARBITRATIONTYPE*/).map(|v| (v == 1) as i64), |v| spi_set_checked(0x2020, if v != 0 { 1 } else { 3 })),
        reg_opt("SystemSettings_Devices_Pen_IhmInkingWithTouchEnabled", "", tr!("Write in the handwriting panel with your fingertip"), "", Kind::Switch, ("Software\\Microsoft\\TabletTip\\1.7", "EnableInkingWithTouch", 1)),
        reg_opt("SystemSettings_Devices_Pen_RightClickEquivalent", BUTTONS, tr!("Use the pen button as a right-click equivalent"), AFTER_SIGN_IN, Kind::Switch, (PEN_EVENTS, "RightMaskEnable", 1)),
        reg_opt("SystemSettings_Devices_Pen_EraseInk", BUTTONS, tr!("Use the top of the pen to erase ink"), AFTER_SIGN_IN, Kind::Switch, (PEN_EVENTS, "EraseEnable", 1)),
        opt("SystemSettings_Devices_Pen_PressAndHold_Enable", BUTTONS, tr!("Press and hold for right-clicking"), AFTER_SIGN_IN, Kind::Switch, || Some((reg_get_dword(HKEY_CURRENT_USER, PEN_EVENTS, "HoldMode") != Some(3)) as i64), |v| reg_set_dword(HKEY_CURRENT_USER, PEN_EVENTS, "HoldMode", if v != 0 { 1 } else { 3 })),
    ]
}

// ------------------------------------------------------------------ USB
fn usb() -> Vec<Opt> {
    vec![
        reg_opt("", "", tr!("Connection notifications"), tr!("Show a notification if there are issues connecting to a USB device"), Kind::Switch, (USB_NOTIFY, "NotifyOnUsbErrors", 1)),
        reg_opt("", "", tr!("Show a notification if this PC is charging slowly over USB"), "", Kind::Switch, (USB_NOTIFY, "NotifyOnWeakCharger", 1)),
        opt("", "", tr!("USB battery saver"), tr!("Stop devices when the screen is off to help save battery. Needs administrator rights"), Kind::Switch, || {
            let mut s = [0u8; 12]; // SYSTEM_POWER_STATUS: flag 128 = no battery
            unsafe { GetSystemPowerStatus(s.as_mut_ptr() as *mut _) };
            (s[1] & 128 == 0).then(|| reg_get_dword(HKEY_LOCAL_MACHINE, USB_REMOVAL, "AttemptRecoveryFromUsbPowerDrain").is_none_or(|v| v != 0) as i64)
        }, |v| run_elevated("devices", &["usb-drain", if v != 0 { "1" } else { "0" }])),
    ]
}
fn metered() -> Opt {
    opt("", tr!("Device settings"), tr!("Download drivers and device software over metered connections"), tr!("Data charges may apply. Needs administrator rights"), Kind::Switch, || Some(reg_get_dword(HKEY_LOCAL_MACHINE, DEVICE_SETUP, "CostedNetworkPolicy").is_some_and(|v| v != 0) as i64), |v| run_elevated("devices", &["metered", if v != 0 { "1" } else { "0" }]))
}

/// A device of the Plug and Play tree.
#[derive(Clone, Default)]
struct Pnp {
    name: String,
    instance: String,
    maker: String,
    service: String,
    disabled: bool,
    problem: u32,
    battery: Option<u8>,
}
/// The present devices that `want(instance id, class)` picks.
fn pnp(want: impl Fn(&str, &str) -> bool) -> Vec<Pnp> {
    const BATTERY: PropKey = PropKey { fmtid: iid("104ea319-6ee2-4701-bd47-8ddbf425bbe5"), pid: 2 };
    let mut out = vec![];
    unsafe {
        let set = SetupDiGetClassDevsW(std::ptr::null(), std::ptr::null(), 0, 0x2 | 0x4 /*DIGCF_PRESENT | ALLCLASSES*/);
        if set == -1 {
            return out;
        }
        for i in 0.. {
            let mut d: SpDevinfoData = zeroed();
            d.cb = std::mem::size_of::<SpDevinfoData>() as u32;
            if SetupDiEnumDeviceInfo(set, i, &mut d) == 0 {
                break;
            }
            let text = |id: u32| {
                let mut b = [0u16; 512];
                let mut t = 0u32;
                let ok = SetupDiGetDeviceRegistryPropertyW(set, &d, id, &mut t, b.as_mut_ptr() as *mut u8, 1022, std::ptr::null_mut()) != 0;
                if ok { from_wz(&b) } else { String::new() }
            };
            let mut ib = [0u16; 512];
            SetupDiGetDeviceInstanceIdW(set, &d, ib.as_mut_ptr(), 511, std::ptr::null_mut());
            let instance = from_wz(&ib);
            if !want(&instance, &text(7 /*SPDRP_CLASS*/)) {
                continue;
            }
            let (mut status, mut problem) = (0u32, 0u32);
            CM_Get_DevNode_Status(&mut status, &mut problem, d.inst, 0);
            let (mut t, mut level) = (0u32, 0u8);
            let battery = SetupDiGetDevicePropertyW(set, &d, &BATTERY, &mut t, &mut level, 1, std::ptr::null_mut(), 0) != 0 && t == 3 /*DEVPROP_TYPE_BYTE*/;
            let name = Some(text(0xC /*SPDRP_FRIENDLYNAME*/)).filter(|n| !n.is_empty()).unwrap_or_else(|| text(0));
            out.push(Pnp { name, maker: text(0xB), service: text(4), disabled: problem == 22, problem, battery: battery.then_some(level), instance });
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    out
}
/// Turn a device on or off or remove it, with Windows' pnputil (administrator).
fn pnputil(verb: &str, instance: &str) -> bool {
    let exe = expand_env("%SystemRoot%\\System32\\pnputil.exe");
    let code = std::process::Command::new(exe).args([&format!("/{verb}-device"), instance]).creation_flags(0x0800_0000 /*CREATE_NO_WINDOW*/).status().ok().and_then(|s| s.code());
    matches!(code, Some(0 | 3010 /*restart needed*/))
}
fn device_properties(hwnd: HWND, instance: &str) {
    run(hwnd, format!("rundll32.exe devmgr.dll,DeviceProperties_RunDLL /DeviceID \"{instance}\""));
}

struct Usb4 {
    list: Load<Vec<Pnp>>,
}
fn usb4() -> Vec<Pnp> {
    pnp(|i, _| i.to_ascii_uppercase().starts_with("USB4\\"))
}
fn usb4_lines(d: &Pnp) -> Vec<(&'static str, String)> {
    vec![(tr!("Device instance ID"), d.instance.clone()), (tr!("Manufacturer"), d.maker.clone()), (tr!("Status"), if d.problem == 0 { tr!("Working").into() } else { tf!("Problem code {0}", d.problem) })]
}
impl Native for Usb4 {
    fn draw(&self, p: &mut Pen) {
        p.native_row(tr!("Refresh"), tr!("Look for USB4 hubs and devices again"), 0, Ctl::Button(tr!("Refresh").into()), true, 1);
        let l = self.list.get();
        let Some(l) = l.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        if l.is_empty() {
            return p.para(tr!("No USB4 hubs or devices were found."), p.t.dim);
        }
        p.native_row(tr!("Copy details"), tr!("Copy all the details to the clipboard"), 0, Ctl::Button(tr!("Copy").into()), true, 2);
        for d in l {
            p.section(&d.name);
            for (k, v) in usb4_lines(d) {
                p.kv(k, &v);
            }
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        if id == 1 {
            return self.list.again(hwnd, usb4);
        }
        let g = self.list.get();
        let s: Vec<String> = g.iter().flatten().map(|d| format!("{}\r\n{}", d.name, usb4_lines(d).iter().map(|(k, v)| format!("  {k}: {v}\r\n")).collect::<String>())).collect();
        crate::fileops::set_clipboard_text(hwnd, &s.join("\r\n"));
    }
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ Bluetooth
const AEP: i32 = 5; // DeviceInformationKind.AssociationEndpoint
const IID_DEVINFO_STATICS2: GUID = iid("493b4f34-a84f-45fd-9167-15d1cb1bd1f9");
const IID_DEVINFO2: GUID = iid("f156a638-7997-48d9-a10c-269d46533f48");
pub(super) const IID_PAIRING2: GUID = iid("f68612fd-0aee-4328-85cc-1c742bb1790d");
/// (class, statics, statics with the selectors) of classic and LE devices.
const BT_KINDS: [(&str, GUID, GUID); 2] = [
    ("Windows.Devices.Bluetooth.BluetoothDevice", iid("0991df51-57db-4725-bbd7-84f64327ec2c"), iid("c29e8e2f-4e14-4477-aa1b-b8b47e5b7ece")),
    ("Windows.Devices.Bluetooth.BluetoothLEDevice", iid("c8cf1a19-f0b6-4bf0-8689-41303de2d9f4"), iid("5f12c06b-3bac-43e8-ad16-563271bd41c2")),
];
type AsyncWithId = unsafe extern "system" fn(*mut c_void, HSTRING, *mut *mut c_void) -> HRESULT;
type DevInfoCall = unsafe extern "system" fn(*mut c_void, HSTRING, *mut c_void, i32, *mut *mut c_void) -> HRESULT;

#[derive(Clone, Default)]
struct BtDevice {
    id: String,
    name: String,
    connected: bool,
    /// Major class of classic Bluetooth.
    major: i32,
    addr: u64,
    battery: Option<u8>,
}
#[derive(Default)]
struct BtState {
    /// None: this PC has no Bluetooth.
    radio: Option<bool>,
    devices: Vec<BtDevice>,
    others: Vec<sysdata::Device>,
}

fn devinfo_statics() -> Option<Com> {
    winrt::factory("Windows.Devices.Enumeration.DeviceInformation", &IID_DEVINFO_STATICS2)
}
/// CreateFromIdAsync (7), FindAllAsync (8) or CreateWatcher (9), for association endpoints.
pub(super) fn devinfo_call(slot: usize, arg: &str) -> Option<Com> {
    let st = devinfo_statics()?;
    let h = HStr::new(arg);
    let mut p: *mut c_void = std::ptr::null_mut();
    let r = unsafe { st.f::<DevInfoCall>(slot)(st.0, h.0, std::ptr::null_mut(), AEP, &mut p) };
    (r == 0 && !p.is_null()).then(|| Com(p))
}
/// The query for the paired devices, or for the ones around that aren't.
fn bt_selector(kind: usize, paired: bool) -> Option<String> {
    let st = winrt::factory(BT_KINDS[kind].0, &BT_KINDS[kind].2)?;
    let mut h: HSTRING = std::ptr::null_mut();
    let f: unsafe extern "system" fn(*mut c_void, u8, *mut HSTRING) -> HRESULT = unsafe { st.f(6) };
    (unsafe { f(st.0, paired as u8, &mut h) } == 0).then(|| winrt::take_hstring(h))
}
pub(super) fn pairing_of(info: &Com) -> Option<Com> {
    winrt::get_obj(&unsafe { info.query(&IID_DEVINFO2) }?, 7)
}
fn bt_radios() -> Vec<Com> {
    let st = winrt::factory("Windows.Devices.Radios.Radio", &iid("5fb6a12e-67cb-46ae-aae9-65919f86eff4"));
    let all = st.and_then(|st| winrt::await_obj(winrt::get_obj(&st, 6), 3000)).map(|v| winrt::vector_items(&v)).unwrap_or_default();
    all.into_iter().filter(|r| winrt::get_i32(r, 11) == Some(3 /*Bluetooth*/)).collect()
}
fn bt_set_radio(on: bool) -> bool {
    let mut ok = false;
    for r in bt_radios() {
        // SetStateAsync(1 = on, 2 = off) -> RadioAccessStatus, 1 = allowed
        let f: unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> HRESULT = unsafe { r.f(6) };
        let mut op: *mut c_void = std::ptr::null_mut();
        if unsafe { f(r.0, if on { 1 } else { 2 }, &mut op) } == 0 && !op.is_null() {
            ok |= winrt::await_i32(Some(Com(op)), 5000) == Some(1);
        }
    }
    ok
}
fn get_u64(o: &Com, slot: usize) -> u64 {
    let mut v = 0u64;
    let f: unsafe extern "system" fn(*mut c_void, *mut u64) -> HRESULT = unsafe { o.f(slot) };
    if unsafe { f(o.0, &mut v) } == 0 { v } else { 0 }
}
fn get_u16(o: &Com, slot: usize) -> u16 {
    let mut v = 0u16;
    let f: unsafe extern "system" fn(*mut c_void, *mut u16) -> HRESULT = unsafe { o.f(slot) };
    if unsafe { f(o.0, &mut v) } == 0 { v } else { 0 }
}

fn bt_paired() -> Vec<BtDevice> {
    let mut out: Vec<BtDevice> = vec![];
    for (k, (class, statics, _)) in BT_KINDS.iter().enumerate() {
        let Some(list) = bt_selector(k, true).and_then(|s| winrt::await_obj(devinfo_call(8, &s), 8000)) else { continue };
        for i in winrt::vector_items(&list) {
            if pairing_of(&i).and_then(|p| winrt::get_bool(&p, 6)) != Some(true) {
                continue;
            }
            let mut d = BtDevice { id: winrt::get_string(&i, 6), name: winrt::get_string(&i, 7), ..Default::default() };
            let dev = winrt::factory(class, statics).and_then(|st| {
                let h = HStr::new(&d.id);
                let mut op: *mut c_void = std::ptr::null_mut();
                let r = unsafe { st.f::<AsyncWithId>(6)(st.0, h.0, &mut op) };
                winrt::await_obj((r == 0 && !op.is_null()).then(|| Com(op)), 3000)
            });
            if let Some(dev) = dev {
                if k == 0 {
                    d.connected = winrt::get_i32(&dev, 12) == Some(1);
                    d.addr = get_u64(&dev, 13);
                    d.major = winrt::get_obj(&dev, 9).and_then(|c| winrt::get_i32(&c, 7)).unwrap_or(0);
                } else {
                    d.connected = winrt::get_i32(&dev, 9) == Some(1);
                    d.addr = get_u64(&dev, 10);
                    let look = unsafe { dev.query(&iid("26f062b3-7aee-4d31-baba-b1b9775f5916")) }.and_then(|d| winrt::get_obj(&d, 7));
                    d.major = match look.map_or(0, |a| get_u16(&a, 7)) {
                        1 => 2,           // phone
                        2 => 1,           // computer
                        0xF => 5,         // keyboard, mouse, gamepad
                        0x21 | 0x25 => 4, // speakers, earbuds
                        _ => 0,
                    };
                }
            }
            // a device with both kinds of Bluetooth is there twice
            match out.iter_mut().find(|x| x.addr != 0 && x.addr == d.addr) {
                Some(x) => x.connected |= d.connected,
                None if !d.name.trim().is_empty() => out.push(d),
                None => {}
            }
        }
    }
    let nodes = pnp(|i, _| i.to_ascii_uppercase().starts_with("BTH"));
    for d in out.iter_mut().filter(|d| d.addr != 0 && d.connected) {
        let addr = format!("{:012X}", d.addr);
        d.battery = nodes.iter().filter(|n| n.instance.to_ascii_uppercase().contains(&addr)).find_map(|n| n.battery);
    }
    out.sort_by_key(|d| (!d.connected, d.name.to_lowercase()));
    out
}
pub(super) fn bt_unpair(id: &str) -> bool {
    let r = winrt::await_obj(devinfo_call(7, id), 5000).and_then(|i| pairing_of(&i)).and_then(|p| unsafe { p.query(&IID_PAIRING2) }).and_then(|p| winrt::await_obj(winrt::get_obj(&p, 9), 30000));
    matches!(r.and_then(|r| winrt::get_i32(&r, 6)), Some(0 | 1))
}

/// A COM object that may be used from any thread (WinRT's agile ones).
pub(super) struct Agile(pub(super) Com);
unsafe impl Send for Agile {}
unsafe impl Sync for Agile {}
/// Keep an object that a callback got.
pub(super) unsafe fn keep(p: *mut c_void) -> Agile {
    let f: unsafe extern "system" fn(*mut c_void) -> u32 = vfn(p, 1);
    f(p);
    Agile(Com(p))
}

/// A TypedEventHandler: Invoke(sender, args).
#[repr(C)]
struct Handler {
    vtbl: &'static [usize; 4],
    refs: AtomicU32,
    iid: GUID,
    f: Box<dyn Fn(*mut c_void) + Send + Sync>,
}
unsafe extern "system" fn handler_query(this: *mut Handler, id: *const GUID, out: *mut *mut c_void) -> HRESULT {
    const IUNKNOWN: GUID = iid("00000000-0000-0000-c000-000000000046");
    const IAGILE: GUID = iid("94ea2b94-e9cc-49e0-c0ff-ee64ca8f5b90");
    if *id == IUNKNOWN || *id == IAGILE || *id == (*this).iid {
        handler_addref(this);
        *out = this as *mut c_void;
        return 0;
    }
    *out = std::ptr::null_mut();
    0x8000_4002u32 as HRESULT // E_NOINTERFACE
}
unsafe extern "system" fn handler_addref(this: *mut Handler) -> u32 {
    (*this).refs.fetch_add(1, Ordering::AcqRel) + 1
}
unsafe extern "system" fn handler_release(this: *mut Handler) -> u32 {
    let n = (*this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        drop(Box::from_raw(this));
    }
    n
}
unsafe extern "system" fn handler_invoke(this: *mut Handler, _sender: *mut c_void, args: *mut c_void) -> HRESULT {
    if !args.is_null() {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ((*this).f)(args)));
    }
    0
}
/// Listen to an event (its add_ method is at `slot`) with a handler of type `id`.
pub(super) fn listen(o: &Com, slot: usize, id: GUID, f: impl Fn(*mut c_void) + Send + Sync + 'static) -> bool {
    static VTBL: std::sync::OnceLock<[usize; 4]> = std::sync::OnceLock::new();
    let vtbl = VTBL.get_or_init(|| [handler_query as *const () as usize, handler_addref as *const () as usize, handler_release as *const () as usize, handler_invoke as *const () as usize]);
    let h = Com(Box::into_raw(Box::new(Handler { vtbl, refs: AtomicU32::new(1), iid: id, f: Box::new(f) })) as *mut c_void);
    let add: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> HRESULT = unsafe { o.f(slot) };
    let mut token = 0i64;
    unsafe { add(o.0, h.0, &mut token) == 0 }
}

/// A question of the device being paired.
struct Ask {
    /// 4 = type the PIN, 8 = compare it, else only confirm
    kind: i32,
    pin: String,
    args: Agile,
    deferral: Option<Agile>,
}
#[derive(Default)]
struct Air {
    scanning: bool,
    stop: bool,
    /// Devices around that aren't paired; only grows during a search.
    found: Vec<(String, String, Agile)>,
    /// What happens with the pairing.
    status: String,
    failed: bool,
    pairing: bool,
    ask: Option<Ask>,
}
type AirRef = Arc<Mutex<Air>>;

/// Look for devices for half a minute, or until stopped.
fn bt_scan(air: AirRef, hwnd: HWND) {
    const ADDED: GUID = iid("03c5a07b-990c-5d09-b0b8-5734eaa38222");
    const UPDATED: GUID = iid("906f1254-79ad-54fc-93c4-cdb99b437899");
    type Call = unsafe extern "system" fn(*mut c_void) -> HRESULT;
    let mut watchers = vec![];
    for k in 0..BT_KINDS.len() {
        let Some(w) = bt_selector(k, false).and_then(|s| devinfo_call(9, &s)) else { continue };
        let a = air.clone();
        let mut ok = listen(&w, 6, ADDED, move |info| {
            let info = unsafe { keep(info) };
            if pairing_of(&info.0).and_then(|p| winrt::get_bool(&p, 6)) == Some(true) {
                return;
            }
            let (id, name) = (winrt::get_string(&info.0, 6), winrt::get_string(&info.0, 7));
            let mut a = a.lock().unwrap();
            if !a.found.iter().any(|f| f.0 == id) {
                a.found.push((id, name, info));
            }
            drop(a);
            invalidate(hwnd);
        });
        // names often come later
        let a = air.clone();
        ok &= listen(&w, 8, UPDATED, move |up| {
            let id = winrt::get_string(&std::mem::ManuallyDrop::new(Com(up)), 6);
            let mut a = a.lock().unwrap();
            let Some(f) = a.found.iter_mut().find(|f| f.0 == id) else { return };
            let update: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = unsafe { f.2 .0.f(12) };
            unsafe { update(f.2 .0 .0, up) };
            let name = winrt::get_string(&f.2 .0, 7);
            if name != f.1 {
                f.1 = name;
                invalidate(hwnd);
            }
        });
        if ok && unsafe { w.f::<Call>(17)(w.0) } == 0 {
            watchers.push(w);
        }
    }
    let t0 = std::time::Instant::now();
    while !watchers.is_empty() && t0.elapsed().as_secs() < 30 && !air.lock().unwrap().stop {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    for w in &watchers {
        unsafe { w.f::<Call>(18)(w.0) };
    }
    let mut a = air.lock().unwrap();
    a.scanning = false;
    if watchers.is_empty() {
        a.failed = true;
        a.status = tr!("Couldn't look for devices.").into();
    }
    drop(a);
    invalidate(hwnd);
}

/// Pair a device; its questions go to the page through `Air::ask`.
fn bt_pair(air: &AirRef, hwnd: HWND, id: &str, name: &str) -> Result<(), String> {
    const REQUESTED: GUID = iid("fa65231f-4178-5de1-b2cc-03e22d7702b4");
    let gone = || tf!("Couldn't find {0}. Make sure it's still discoverable, then try again.", name);
    let info = winrt::await_obj(devinfo_call(7, id), 10000).ok_or_else(gone)?;
    let custom = pairing_of(&info).and_then(|p| unsafe { p.query(&IID_PAIRING2) }).and_then(|p| winrt::get_obj(&p, 7)).ok_or_else(gone)?;
    let (a, n) = (air.clone(), name.to_string());
    let heard = listen(&custom, 9, REQUESTED, move |args| {
        let args = unsafe { keep(args) };
        let kind = winrt::get_i32(&args.0, 7).unwrap_or(1);
        let pin = if kind & 0xA != 0 { winrt::get_string(&args.0, 8) } else { String::new() };
        let accept = |a: &Agile| unsafe {
            let f: unsafe extern "system" fn(*mut c_void) -> HRESULT = a.0.f(9);
            f(a.0 .0);
        };
        let mut a = a.lock().unwrap();
        match kind {
            // the user already chose the device
            1 => accept(&args),
            2 => {
                a.status = tf!("Type {0} on {1}, then press Enter on it.", pin, n);
                accept(&args);
            }
            _ => {
                let deferral = winrt::get_obj(&args.0, 11).map(Agile);
                a.ask = Some(Ask { kind, pin, args, deferral });
            }
        }
        drop(a);
        invalidate(hwnd);
    });
    if !heard {
        return Err(gone());
    }
    // PairAsync(ConfirmOnly | DisplayPin | ProvidePin | ConfirmPinMatch)
    let f: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT = unsafe { custom.f(6) };
    let mut op: *mut c_void = std::ptr::null_mut();
    let r = unsafe { f(custom.0, 0xF, &mut op) };
    let res = winrt::await_obj((r == 0 && !op.is_null()).then(|| Com(op)), 120_000);
    match res.and_then(|r| winrt::get_i32(&r, 6)) {
        Some(0 | 3) => Ok(()),
        Some(1 | 4 | 5) => Err(tf!("{0} isn't ready. Put it in pairing mode, then try again.", name)),
        Some(9 | 13) => Err(tr!("The PIN wasn't right. Try again.").into()),
        Some(14 | 17) => Err(tr!("The pairing was canceled.").into()),
        Some(10) => Err(tf!("{0} has nothing this PC can use.", name)),
        _ => Err(tf!("Couldn't connect to {0}. Try again.", name)),
    }
}
/// Answer the question of `bt_pair`.
fn bt_answer(a: Ask, yes: bool, pin: Option<String>) {
    unsafe {
        let o = &a.args.0;
        if let Some(pin) = pin {
            let h = HStr::new(&pin);
            let f: unsafe extern "system" fn(*mut c_void, HSTRING) -> HRESULT = o.f(10);
            f(o.0, h.0);
        } else if yes {
            let f: unsafe extern "system" fn(*mut c_void) -> HRESULT = o.f(9);
            f(o.0);
        }
        if let Some(d) = &a.deferral {
            let f: unsafe extern "system" fn(*mut c_void) -> HRESULT = d.0.f(6);
            f(d.0 .0);
        }
    }
}

/// Connect or disconnect Bluetooth headphones and speakers, through the
/// kernel streaming filter behind their sound endpoints (KSPROPSETID_BtAudio).
fn bt_audio(addr: u64, name: &str, connect: bool) -> bool {
    #[repr(C)]
    struct KsProperty {
        set: GUID,
        id: u32,
        flags: u32,
    }
    const CLSID_ENUMERATOR: GUID = iid("bcde0395-e52f-467c-8e3d-c4579291692e");
    const IID_ENUMERATOR: GUID = iid("a95664d2-9614-4f35-a746-de8db63617e6");
    type Out = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
    let addr = format!("{addr:012x}");
    let mut done = false;
    unsafe {
        let mut p: *mut c_void = std::ptr::null_mut();
        if CoCreateInstance(&CLSID_ENUMERATOR, std::ptr::null_mut(), CLSCTX_ALL, &IID_ENUMERATOR, &mut p) != 0 || p.is_null() {
            return false;
        }
        let en = Com(p);
        let activate = |dev: &Com, id: GUID| {
            let f: unsafe extern "system" fn(*mut c_void, *const GUID, u32, *mut c_void, *mut *mut c_void) -> HRESULT = dev.f(3);
            let mut p: *mut c_void = std::ptr::null_mut();
            (f(dev.0, &id, CLSCTX_ALL, std::ptr::null_mut(), &mut p) == 0 && !p.is_null()).then(|| Com(p))
        };
        let mut p: *mut c_void = std::ptr::null_mut();
        let list: unsafe extern "system" fn(*mut c_void, i32, u32, *mut *mut c_void) -> HRESULT = en.f(3);
        if list(en.0, 2 /*eAll*/, 0xF, &mut p) != 0 || p.is_null() {
            return false;
        }
        let list = Com(p);
        let mut n = 0u32;
        list.f::<unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT>(3)(list.0, &mut n);
        let mut seen: Vec<String> = vec![];
        for i in 0..n {
            let mut p: *mut c_void = std::ptr::null_mut();
            if list.f::<unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT>(4)(list.0, i, &mut p) != 0 || p.is_null() {
                continue;
            }
            let dev = Com(p);
            // endpoint -> its connector -> the device on the other side
            let Some(topo) = activate(&dev, iid("2a07407e-6497-4a18-9787-32f79bd0d98f")) else { continue };
            let mut p: *mut c_void = std::ptr::null_mut();
            if topo.f::<unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT>(4)(topo.0, 0, &mut p) != 0 || p.is_null() {
                continue;
            }
            let con = Com(p);
            let mut s: *mut c_void = std::ptr::null_mut();
            if con.f::<Out>(10)(con.0, &mut s) != 0 || s.is_null() {
                continue;
            }
            let id = take_cotask_str(s as *mut u16);
            let low = id.to_lowercase();
            let hands_free = low.contains("bthhfenum") && endpoint_name(&dev).contains(name);
            if !(low.contains("bthenum") && low.contains(&addr) || hands_free) || seen.contains(&id) {
                continue;
            }
            let mut p: *mut c_void = std::ptr::null_mut();
            if en.f::<unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> HRESULT>(5)(en.0, wz(&id).as_ptr(), &mut p) != 0 || p.is_null() {
                continue;
            }
            seen.push(id);
            let Some(ks) = activate(&Com(p), iid("28f54685-06fd-11d2-b27a-00a0c9223196")) else { continue };
            let prop = KsProperty { set: iid("7fa06c40-b8f6-4c7e-8556-e8c33a12e54d"), id: !connect as u32, flags: 1 /*KSPROPERTY_TYPE_GET*/ };
            let mut got = 0u32;
            let f: unsafe extern "system" fn(*mut c_void, *const KsProperty, u32, *mut c_void, u32, *mut u32) -> HRESULT = ks.f(3);
            done |= f(ks.0, &prop, std::mem::size_of::<KsProperty>() as u32, std::ptr::null_mut(), 0, &mut got) >= 0;
        }
    }
    done
}
unsafe fn endpoint_name(dev: &Com) -> String {
    const NAME: PropKey = PropKey { fmtid: iid("a45c254e-df1c-4efd-8020-67d146a850e0"), pid: 14 };
    let mut p: *mut c_void = std::ptr::null_mut();
    if dev.f::<unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT>(4)(dev.0, 0, &mut p) != 0 || p.is_null() {
        return String::new();
    }
    let store = Com(p);
    let mut v = [0u64; 3];
    if store.f::<unsafe extern "system" fn(*mut c_void, *const PropKey, *mut c_void) -> HRESULT>(5)(store.0, &NAME, v.as_mut_ptr() as *mut c_void) != 0 {
        return String::new();
    }
    let s = if v[0] as u16 == 31 && v[1] != 0 { from_ptr(v[1] as *const u16) } else { String::new() };
    PropVariantClear(v.as_mut_ptr() as *mut c_void);
    s
}

// ------------------------------------------------------------------ Bluetooth & devices pages
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Main,
    Bluetooth,
    Other,
}
const RADIO: u32 = 1000;
const ADD: u32 = 1001;
const ADD_OTHER: u32 = 1002;
const YES: u32 = 1003;
const NO: u32 = 1004;
const FOUND: u32 = 10_000;
const PAIRED: u32 = 20_000;
const OTHER: u32 = 30_000;

struct Devices {
    part: Part,
    data: Load<BtState>,
    air: AirRef,
    note: Note,
    form: Form,
}
fn load_devices(part: Part) -> BtState {
    let mut s = if part == Part::Other {
        BtState::default()
    } else {
        mta(|| {
            let radios = bt_radios();
            let radio = radios.first().map(|_| radios.iter().any(|r| winrt::get_i32(r, 9) == Some(1)));
            BtState { radio, devices: if radio.is_some() { bt_paired() } else { vec![] }, others: vec![] }
        })
        .unwrap_or_default()
    };
    if part != Part::Bluetooth {
        s.others = sysdata::dev_info().devices;
        s.others.retain(|o| !o.class.eq_ignore_ascii_case("Bluetooth") && !s.devices.iter().any(|d| d.name == o.name));
    }
    s
}
impl Devices {
    fn new(hwnd: HWND, part: Part) -> Devices {
        let mut opts = vec![];
        if part != Part::Other {
            opts.push(reg_opt("", tr!("Device settings"), tr!("Show notifications to connect using Swift Pair"), tr!("Connect to supported Bluetooth devices quickly when they're close by and in pairing mode"), Kind::Switch, (BLUETOOTH, "QuickPair", 1)));
            opts.push(reg_opt("", tr!("Device settings"), tr!("Bluetooth devices discovery"), tr!("Default shows common accessories, Advanced shows all types of devices"), Kind::Pick(&[("Default", 0), ("Advanced", 1)]), (BLUETOOTH, "AdvancedDiscoveryMode", 0)));
        }
        if part != Part::Bluetooth {
            opts.push(metered());
        }
        let mut form = Form::new(hwnd, opts, true);
        form = match part {
            Part::Main => form.links(&[(tr!("Sound"), tr!("Volume, output and input devices"), "SettingsPageAudio"), (tr!("Display"), tr!("Monitors, brightness, night light"), "SettingsPagePCSystemDisplay")]),
            Part::Other => form.links(&[("Bluetooth & devices", tr!("Bluetooth devices, pairing"), "SettingsPageDevices")]),
            Part::Bluetooth => form,
        };
        if part != Part::Other && path_exists(&expand_env("%SystemRoot%\\System32\\fsquirt.exe")) {
            form = form.run(tr!("Send or receive files via Bluetooth"), "", "fsquirt.exe");
        }
        if part != Part::Other && path_exists(&expand_env("%SystemRoot%\\System32\\bthprops.cpl")) {
            form = form.run(tr!("More Bluetooth settings"), tr!("Discovery, notifications, COM ports, hardware"), "rundll32.exe shell32.dll,Control_RunDLL bthprops.cpl,,1");
        }
        form.links.push((tr!("Devices and Printers").into(), String::new(), Hot::Act(Action::Page(Page::Devices))));
        Devices { part, data: Load::new(hwnd, move || load_devices(part)), air: AirRef::default(), note: Note::default(), form }
    }
    /// Do something on a thread, then load the lists again.
    fn change(&self, hwnd: HWND, failed: String, f: impl FnOnce() -> bool + Send + 'static) {
        let (part, note) = (self.part, self.note.clone());
        self.data.again(hwnd, move || {
            note.check(f(), &failed);
            load_devices(part)
        });
    }
    fn draw_air(&self, p: &mut Pen, on: bool) {
        let a = self.air.lock().unwrap();
        let ctl = if a.scanning { tr!("Stop") } else { tr!("Add device") };
        p.native_row(tr!("Add device"), if a.scanning { tr!("Looking for devices. Make sure yours is on and discoverable.") } else { tr!("Mouse, keyboard, pen, audio, controller and more") }, 0, Ctl::Button(ctl.into()), on && !a.pairing, ADD);
        if !a.status.is_empty() {
            p.para(&a.status, if a.failed { p.t.danger } else { p.t.text });
        }
        if let Some(q) = &a.ask {
            match q.kind {
                4 => p.native_row(tr!("Enter the PIN for the device"), tr!("It's often 0000 or 1234, or shown on the device"), 1, Ctl::Button(tr!("Enter PIN").into()), true, YES),
                8 => p.native_row(&tf!("Does the PIN on the device match {0}?", q.pin), "", 1, Ctl::Button(tr!("Yes, connect").into()), true, YES),
                _ => p.native_row(tr!("Connect to this device?"), "", 1, Ctl::Button(tr!("Connect").into()), true, YES),
            }
            p.native_row("Don't connect", "", 1, Ctl::Button(tr!("Cancel").into()), true, NO);
        }
        for (i, (_, name, _)) in a.found.iter().enumerate().filter(|(_, f)| !f.1.trim().is_empty()) {
            p.native_row(name, tr!("Not paired"), 1, Ctl::Button(tr!("Pair").into()), on && !a.pairing, FOUND + i as u32);
        }
    }
    fn draw_paired(&self, p: &mut Pen, s: &BtState, title: &str, majors: &dyn Fn(i32) -> bool) {
        let mut first = true;
        for (i, d) in s.devices.iter().enumerate().filter(|(_, d)| majors(d.major)) {
            if std::mem::take(&mut first) && !title.is_empty() {
                p.section(title);
            }
            let mut t = if d.connected { tr!("Connected") } else { tr!("Paired") }.to_string();
            if let Some(b) = d.battery {
                t = format!("{t}  \u{2022}  Battery {b}%");
            }
            p.native_row(&d.name, &t, 0, Ctl::Combo(tr!("More options").into()), true, PAIRED + i as u32);
        }
        if self.part == Part::Bluetooth {
            return;
        }
        for (i, d) in s.others.iter().enumerate().filter(|(_, d)| majors(major_of(&d.class))) {
            if std::mem::take(&mut first) && !title.is_empty() {
                p.section(title);
            }
            p.native_row(&d.name, sysdata::DEVICE_CLASSES.iter().find(|c| c.0.eq_ignore_ascii_case(&d.class)).map_or("", |c| c.1), 0, Ctl::Combo(tr!("More options").into()), true, OTHER + i as u32);
        }
    }
    fn pair(&self, hwnd: HWND, i: usize) {
        let (id, name) = {
            let mut a = self.air.lock().unwrap();
            let Some((id, name, _)) = a.found.get(i).map(|f| (f.0.clone(), f.1.clone(), ())) else { return };
            a.stop = true;
            a.pairing = true;
            a.failed = false;
            a.ask = None;
            a.status = tf!("Connecting to {0}...", name);
            (id, name)
        };
        let (air, part) = (self.air.clone(), self.part);
        self.data.again(hwnd, move || {
            let (a, id2, n) = (air.clone(), id.clone(), name.clone());
            let r = mta(move || bt_pair(&a, hwnd, &id2, &n)).unwrap_or_else(|| Err(tf!("Couldn't connect to {0}. Try again.", name)));
            let mut a = air.lock().unwrap();
            a.pairing = false;
            a.ask = None;
            a.failed = r.is_err();
            a.status = match r {
                Ok(()) => {
                    a.found.retain(|f| f.0 != id);
                    tf!("{0} is ready to use.", name)
                }
                Err(e) => e,
            };
            drop(a);
            invalidate(hwnd);
            load_devices(part)
        });
    }
}
/// The major Bluetooth class that a device class is most like.
fn major_of(class: &str) -> i32 {
    match class.to_ascii_lowercase().as_str() {
        "keyboard" | "mouse" => 5,
        "audioendpoint" => 4,
        "monitor" => 100,
        "wpd" => 2,
        _ => 0,
    }
}
impl Drop for Devices {
    fn drop(&mut self) {
        let mut a = self.air.lock().unwrap();
        a.stop = true;
        if let Some(q) = a.ask.take() {
            drop(a);
            bt_answer(q, false, None);
        }
    }
}
impl Native for Devices {
    fn draw(&self, p: &mut Pen) {
        self.note.draw(p);
        let g = self.data.get();
        let Some(s) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        if self.part == Part::Other {
            p.native_row(tr!("Add a device"), tr!("Projectors, media devices and everything else"), 0, Ctl::Button(tr!("Add device").into()), true, ADD_OTHER);
        } else {
            match s.radio {
                Some(on) => {
                    p.native_row("Bluetooth", &if on { tf!("Discoverable as \"{0}\"", computer_name()) } else { tr!("Turn it on to connect devices").into() }, 0, Ctl::Switch(on), true, RADIO);
                    self.draw_air(p, on);
                }
                None => p.para(tr!("This PC doesn't have Bluetooth, or its driver isn't installed."), p.t.dim),
            }
            if self.part == Part::Main {
                p.native_row(tr!("Add another kind of device"), tr!("Wireless displays, docks, network devices"), 0, Ctl::Button(tr!("Add device").into()), true, ADD_OTHER);
            }
        }
        match self.part {
            Part::Bluetooth => self.draw_paired(p, s, tr!("Devices"), &|_| true),
            _ => {
                self.draw_paired(p, s, tr!("Input"), &|m| m == 5);
                self.draw_paired(p, s, tr!("Audio"), &|m| m == 4);
                self.draw_paired(p, s, tr!("Displays"), &|m| m == 100);
                self.draw_paired(p, s, tr!("Other devices"), &|m| !matches!(m, 4 | 5 | 100));
            }
        }
        drop(g);
        self.form.draw(p);
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        match id {
            0..FORM_END => self.form.act(id, hwnd, x, y),
            RADIO => {
                let on = {
                    let mut g = self.data.get();
                    let Some(r) = g.as_mut().and_then(|s| s.radio.as_mut()) else { return };
                    *r = !*r;
                    *r
                };
                self.air.lock().unwrap().stop = true;
                self.change(hwnd, tr!("Couldn't turn Bluetooth on or off.").into(), move || mta(move || bt_set_radio(on)).unwrap_or(false));
            }
            ADD => {
                let mut a = self.air.lock().unwrap();
                if a.scanning {
                    a.stop = true;
                } else {
                    *a = Air { scanning: true, ..Default::default() };
                    let air = self.air.clone();
                    std::thread::spawn(move || mta(move || bt_scan(air, hwnd)));
                }
            }
            ADD_OTHER => run(hwnd, "DevicePairingWizard.exe".into()),
            YES | NO => {
                // the question may be gone by the time the PIN is typed
                let kind = self.air.lock().unwrap().ask.as_ref().map(|q| q.kind);
                let pin = match kind {
                    None => return,
                    Some(4) if id == YES => match dialogs::prompt(hwnd, tr!("Add a device"), "PIN", "").filter(|p| !p.trim().is_empty()) {
                        Some(p) => Some(p.trim().to_string()),
                        None => return,
                    },
                    _ => None,
                };
                if let Some(q) = self.air.lock().unwrap().ask.take() {
                    std::thread::spawn(move || bt_answer(q, id == YES, pin));
                }
            }
            FOUND..PAIRED => self.pair(hwnd, (id - FOUND) as usize),
            PAIRED..OTHER => {
                let Some(d) = self.data.get().as_ref().and_then(|s| s.devices.get((id - PAIRED) as usize).cloned()) else { return };
                let audio = d.major == 4 && d.addr != 0;
                let mut items = vec![tr!("Remove device").to_string()];
                if audio {
                    items.insert(0, if d.connected { tr!("Disconnect") } else { tr!("Connect") }.into());
                }
                match choose(hwnd, x, y, &items, None) {
                    Some(0) if audio => {
                        let failed = if d.connected { tf!("Couldn't disconnect {0}. Make sure it's on and in range.", d.name) } else { tf!("Couldn't connect {0}. Make sure it's on and in range.", d.name) };
                        self.change(hwnd, failed, move || {
                            let ok = bt_audio(d.addr, &d.name, !d.connected);
                            // it takes a moment to show
                            std::thread::sleep(std::time::Duration::from_secs(3));
                            ok
                        });
                    }
                    Some(_) if dialogs::confirm(hwnd, tr!("Remove device"), &tf!("Are you sure you want to remove {0}? You'll have to pair it again to use it.", d.name)) => {
                        self.change(hwnd, tf!("Couldn't remove {0}.", d.name), move || mta(move || bt_unpair(&d.id)).unwrap_or(false));
                    }
                    _ => {}
                }
            }
            OTHER.. => {
                let Some(d) = self.data.get().as_ref().and_then(|s| s.others.get((id - OTHER) as usize).cloned()) else { return };
                let mut items = vec![tr!("Properties").to_string()];
                if !matches!(major_of(&d.class), 4 | 100) {
                    items.push(tr!("Remove device").into());
                }
                match choose(hwnd, x, y, &items, None) {
                    Some(0) => device_properties(hwnd, &d.instance),
                    Some(_) if dialogs::confirm(hwnd, tr!("Remove device"), &tf!("Are you sure you want to remove {0}? It stops working until you connect it again or restart.", d.name)) => {
                        self.change(hwnd, tf!("Couldn't remove {0}.", d.name), move || run_elevated("devices", &["device", "remove", &d.instance]));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        invalidate(hwnd);
    }
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ printers
struct Job {
    id: u32,
    name: String,
    user: String,
    status: u32,
    pages: u32,
}
struct Printer {
    p: sysdata::Printer,
    jobs: Vec<Job>,
}
struct Printers {
    list: Load<Vec<Printer>>,
    form: Form,
    note: Note,
    /// Windows has protected print mode.
    protected: bool,
}
const PR_PROTECTED: u32 = 1003;
const WPP: &str = "Software\\Policies\\Microsoft\\Windows NT\\Printers\\WPP";
const PR_ADD: u32 = 1000;
const PR_SHARED: u32 = 1001;
const PR_REFRESH: u32 = 1002;
const PR_FIRST: u32 = 10_000;
/// Ids of a printer: itself, then its jobs.
const PR_STEP: u32 = 1000;

fn with_printer<T>(name: &str, access: u32, f: impl FnOnce(HANDLE) -> T) -> Option<T> {
    unsafe {
        let mut h: HANDLE = 0;
        let d = PrinterDefaults { datatype: std::ptr::null(), devmode: std::ptr::null(), access };
        if OpenPrinterW(wz(name).as_ptr(), &mut h, &d) == 0 {
            return None;
        }
        let r = f(h);
        ClosePrinter(h);
        Some(r)
    }
}
fn printers() -> Vec<Printer> {
    sysdata::dev_info().printers.into_iter().map(|p| Printer { jobs: if p.jobs > 0 { with_printer(&p.name, 0x8 /*PRINTER_ACCESS_USE*/, jobs).unwrap_or_default() } else { vec![] }, p }).collect()
}
fn jobs(h: HANDLE) -> Vec<Job> {
    unsafe {
        let (mut need, mut n) = (0u32, 0u32);
        EnumJobsW(h, 0, 200, 1, std::ptr::null_mut(), 0, &mut need, &mut n);
        let mut b = vec![0u64; need as usize / 8 + 1];
        if need == 0 || EnumJobsW(h, 0, 200, 1, b.as_mut_ptr() as *mut u8, need, &mut need, &mut n) == 0 {
            return vec![];
        }
        std::slice::from_raw_parts(b.as_ptr() as *const JobInfo1, n as usize).iter().map(|j| Job { id: j.id, name: from_ptr(j.document), user: from_ptr(j.user), status: j.status, pages: j.pages }).collect()
    }
}
fn job_status(s: u32) -> String {
    const NAMES: [(u32, &str); 9] = [(0x1, "Paused"), (0x2, "Error"), (0x4, "Deleting"), (0x8, "Spooling"), (0x10, "Printing"), (0x20, "Offline"), (0x40, "Out of paper"), (0x80, "Printed"), (0x400, "Needs attention")];
    let v: Vec<&str> = NAMES.iter().filter(|(b, _)| s & b != 0).map(|x| x.1).collect();
    if v.is_empty() { tr!("Waiting").into() } else { v.join(", ") }
}
/// Pause (1), resume (2) or empty (3) a queue.
fn printer_control(name: &str, cmd: u32) -> bool {
    with_printer(name, 0x4 /*PRINTER_ACCESS_ADMINISTER*/, |h| unsafe { SetPrinterW(h, 0, std::ptr::null(), cmd) != 0 }).unwrap_or(false)
}
/// Pause (1), resume (2), restart (4) or delete (5) a job.
fn job_control(name: &str, job: u32, cmd: u32) -> bool {
    with_printer(name, 0x8, |h| unsafe { SetJobW(h, job, 0, std::ptr::null(), cmd) != 0 }).unwrap_or(false)
}
fn printer_remove(name: &str) -> bool {
    with_printer(name, 0xF000C /*PRINTER_ALL_ACCESS*/, |h| unsafe { DeletePrinter(h) != 0 }).unwrap_or(false)
}
fn wpp_dll() -> String {
    expand_env("%SystemRoot%\\System32\\WindowsProtectedPrintConfiguration.dll")
}
/// Elevated: turn Windows protected print mode on or off. Windows restarts its spooler.
fn protected_print(on: bool) -> bool {
    com_init();
    let Some(f) = super::recovery::export(&wpp_dll(), if on { "EnableWindowsProtectedPrint" } else { "DisableWindowsProtectedPrint" }) else { return false };
    let f: unsafe extern "system" fn() -> HRESULT = unsafe { std::mem::transmute(f) };
    unsafe { f() >= 0 }
}
impl Printers {
    fn new(hwnd: HWND) -> Printers {
        let manage = opt("", tr!("Printer preferences"), tr!("Let Windows manage my default printer"), tr!("Windows sets it to the one you used most recently at your location"), Kind::Switch, || Some((reg_get_dword(HKEY_CURRENT_USER, WINDOWS_NT, "LegacyDefaultPrinterMode").unwrap_or(0) == 0) as i64), |v| {
            let ok = reg_set_dword(HKEY_CURRENT_USER, WINDOWS_NT, "LegacyDefaultPrinterMode", (v == 0) as u32);
            announce("windows");
            ok
        });
        let mut m = metered();
        m.sec = tr!("Printer preferences");
        Printers { list: Load::new(hwnd, printers), form: Form::new(hwnd, vec![manage, m], true).run(tr!("Print server properties"), tr!("Forms, ports, drivers"), "rundll32.exe printui.dll,PrintUIEntry /s /t0"), note: Note::default(), protected: path_exists(&wpp_dll()) }
    }
    fn change(&self, hwnd: HWND, failed: String, f: impl FnOnce() -> bool + Send + 'static) {
        let note = self.note.clone();
        self.list.again(hwnd, move || {
            note.check(f(), &failed);
            printers()
        });
    }
}
impl Native for Printers {
    fn draw(&self, p: &mut Pen) {
        self.note.draw(p);
        p.native_row(tr!("Add a printer or scanner"), tr!("Finds printers on the network and connected to this PC, or adds one by hand"), 0, Ctl::Button(tr!("Add device").into()), true, PR_ADD);
        p.native_row(tr!("Add a shared printer"), "By its name, such as \\\\computer\\printer", 0, Ctl::Button(tr!("Add").into()), true, PR_SHARED);
        let g = self.list.get();
        match g.as_ref() {
            None => p.para(tr!("Loading..."), p.t.dim),
            Some(l) => {
                p.section("Printers & scanners");
                if l.is_empty() {
                    p.para(tr!("No printers are installed."), p.t.dim);
                }
                for (i, x) in l.iter().enumerate() {
                    let id = PR_FIRST + i as u32 * PR_STEP;
                    let mut d = x.p.status.clone();
                    if x.p.default {
                        d = format!("Default  \u{2022}  {d}");
                    }
                    if x.p.jobs > 0 {
                        d = tf!("{0}  •  {1} in the queue", d, x.p.jobs);
                    }
                    p.native_row(&x.p.name, &d, 0, Ctl::Combo(tr!("Manage").into()), true, id);
                    for (n, j) in x.jobs.iter().enumerate().take(PR_STEP as usize - 1) {
                        let pages = if j.pages > 0 { format!("  \u{2022}  {} pages", j.pages) } else { String::new() };
                        p.native_row(&j.name, &format!("{}  \u{2022}  {}{pages}", job_status(j.status), j.user), 1, Ctl::Combo(tr!("Options").into()), true, id + 1 + n as u32);
                    }
                }
                p.native_row(tr!("Refresh"), tr!("Update the list and what's printing"), 0, Ctl::Button(tr!("Refresh").into()), true, PR_REFRESH);
            }
        }
        drop(g);
        self.form.draw(p);
        if self.protected {
            let n = |v: &str| reg_get_dword(HKEY_LOCAL_MACHINE, WPP, v).unwrap_or(0) != 0;
            let managed = n("WindowsProtectedPrintGroupPolicyState");
            let desc = if managed { tr!("Set by your organization") } else { tr!("Print only through Windows' own modern print system, without drivers from printer makers. Works with Mopria certified printers") };
            p.native_row(tr!("Windows protected print mode"), desc, 0, Ctl::Switch(n("WindowsProtectedPrintMode")), !managed, PR_PROTECTED);
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        match id {
            PR_PROTECTED => {
                let on = reg_get_dword(HKEY_LOCAL_MACHINE, WPP, "WindowsProtectedPrintMode").unwrap_or(0) == 0;
                let ask = if on { tr!("Turn on Windows protected print mode?\n\nWindows removes the printers that need a driver from their maker, and they can't be added while it is on. It can take a minute.") } else { tr!("Turn off Windows protected print mode?\n\nPrinters can use drivers from their makers again. Add back the ones that Windows removed. It can take a minute.") };
                if dialogs::confirm(hwnd, tr!("Windows protected print mode"), ask) {
                    self.change(hwnd, tr!("Windows didn't change protected print mode.").into(), move || run_elevated("devices", &["protected-print", if on { "1" } else { "0" }]));
                }
                return;
            }
            0..FORM_END => return self.form.act(id, hwnd, x, y),
            PR_ADD => return run(hwnd, "rundll32.exe printui.dll,PrintUIEntry /il".into()),
            PR_SHARED => {
                if let Some(n) = dialogs::prompt(hwnd, tr!("Add a shared printer"), tr!("Printer name"), "\\\\").map(|n| n.trim().to_string()).filter(|n| n.len() > 2) {
                    self.change(hwnd, tf!("Couldn't connect to {0}. Check the name and that you may use it.", n), move || unsafe { AddPrinterConnectionW(wz(&n).as_ptr()) != 0 });
                }
                return;
            }
            PR_REFRESH => return self.list.again(hwnd, printers),
            _ if id < PR_FIRST => return,
            _ => {}
        }
        let (i, j) = (((id - PR_FIRST) / PR_STEP) as usize, ((id - PR_FIRST) % PR_STEP) as usize);
        let picked = self.list.get().as_ref().and_then(|l| l.get(i)).map(|x| (x.p.clone(), j.checked_sub(1).and_then(|j| x.jobs.get(j)).map(|j| (j.id, j.name.clone(), j.status))));
        let Some((pr, job)) = picked else { return };
        let name = pr.name.clone();
        if let Some((job, doc, status)) = job {
            let paused = status & 1 != 0;
            let cmd = match choose(hwnd, x, y, &[if paused { tr!("Resume") } else { tr!("Pause") }.into(), tr!("Restart").into(), tr!("Cancel").into()], None) {
                Some(0) => if paused { 2 } else { 1 },
                Some(1) => 4,
                Some(2) if dialogs::confirm(hwnd, tr!("Cancel printing"), &tf!("Cancel printing \"{0}\"?", doc)) => 5,
                _ => return,
            };
            return self.change(hwnd, format!("Couldn't change \"{doc}\"."), move || job_control(&name, job, cmd) || run_elevated("devices", &["job-control", &name, &job.to_string(), &cmd.to_string()]));
        }
        if j != 0 {
            return;
        }
        let paused = pr.status.contains(tr!("Paused"));
        let items = [tr!("Open print queue"), tr!("Set as default"), tr!("Print test page"), tr!("Printing preferences"), tr!("Printer properties"), if paused { tr!("Resume printing") } else { tr!("Pause printing") }, tr!("Cancel all documents"), tr!("Remove")].map(String::from);
        let ui = |flag: &str| run(hwnd, format!("rundll32.exe printui.dll,PrintUIEntry {flag} /n \"{}\"", name.replace('"', "")));
        let control = move |cmd: u32| {
            let n = pr.name;
            move || printer_control(&n, cmd) || run_elevated("devices", &["printer-control", &n, &cmd.to_string()])
        };
        match choose(hwnd, x, y, &items, None) {
            Some(0) => ui("/o"),
            Some(1) => {
                let n = name.clone();
                self.change(hwnd, tf!("Couldn't make {0} the default printer.", name), move || {
                    // else Windows would change it back
                    reg_set_dword(HKEY_CURRENT_USER, WINDOWS_NT, "LegacyDefaultPrinterMode", 1);
                    sysdata::set_default_printer(&n)
                });
                let o = self.form.opts.clone();
                self.form.vals.again(hwnd, move || {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    o.iter().map(|o| (o.get)()).collect()
                });
            }
            Some(2) => ui("/k"),
            Some(3) => ui("/e"),
            Some(4) => ui("/p"),
            Some(5) => self.change(hwnd, tf!("Couldn't change {0}.", name), control(if paused { 2 } else { 1 })),
            Some(6) if dialogs::confirm(hwnd, tr!("Cancel all documents"), &tf!("Cancel all the documents waiting for {0}?", name)) => self.change(hwnd, tf!("Couldn't empty the queue of {0}.", name), control(3)),
            Some(7) if dialogs::confirm(hwnd, tr!("Remove printer"), &tf!("Are you sure you want to remove {0}?", name)) => {
                self.change(hwnd, tf!("Couldn't remove {0}.", name), move || {
                    if name.starts_with("\\\\") {
                        return unsafe { DeletePrinterConnectionW(wz(&name).as_ptr()) != 0 };
                    }
                    printer_remove(&name) || run_elevated("devices", &["printer-remove", &name])
                });
            }
            _ => {}
        }
    }
    fn slide(&mut self, id: u32, v: f64, hwnd: HWND) {
        self.form.slide(id, v, hwnd);
    }
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ cameras
struct Cameras {
    list: Load<Vec<Pnp>>,
    note: Note,
    /// Network cameras of this PC, and the ones a search found (None: no search yet).
    added: Load<Vec<NetCamera>>,
    found: Option<Arc<Load<Option<Vec<NetCamera>>>>>,
    /// The camera whose default image settings are shown.
    image: Option<Image>,
    /// What takes a while.
    busy: Arc<Mutex<String>>,
}
struct Image {
    instance: String,
    name: String,
    controls: Load<Option<Vec<Control>>>,
}
use super::cameras::{Control, NetCamera};
const CAM_SEARCH: u32 = 1000;
const CAM_RESET: u32 = 1001;
const CAM_CLOSE: u32 = 1002;
const CAM_CONTROL: u32 = 1100;
const CAM_FOUND: u32 = 2000;
const CAM_ADDED: u32 = 3000;
impl Cameras {
    fn new(hwnd: HWND) -> Cameras {
        Cameras { list: Load::new(hwnd, cameras), note: Note::default(), added: Load::new(hwnd, || super::cameras::network(true).unwrap_or_default()), found: None, image: None, busy: Default::default() }
    }
    /// Change something of the network cameras, then read the lists again.
    fn network(&self, hwnd: HWND, what: String, f: impl FnOnce() -> Result<(), String> + Send + 'static) {
        {
            let mut b = self.busy.lock().unwrap();
            if !b.is_empty() {
                return;
            }
            *b = what;
        }
        let (note, busy, found) = (self.note.clone(), self.busy.clone(), self.found.clone());
        self.added.again(hwnd, move || {
            note.set(&f().err().unwrap_or_default());
            let now = super::cameras::network(true).unwrap_or_default();
            if let Some(Some(l)) = found.as_ref().map(|f| f.get()).as_deref_mut().and_then(|l| l.as_mut()) {
                l.retain(|c| !now.iter().any(|n| n.id == c.id));
            }
            busy.lock().unwrap().clear();
            now
        });
        // Windows needs a moment to make the camera's device
        self.list.again(hwnd, || {
            std::thread::sleep(std::time::Duration::from_secs(4));
            cameras()
        });
        invalidate(hwnd);
    }
    fn set_image(&self, hwnd: HWND, what: Option<(u32, i32)>) {
        let Some(i) = &self.image else { return };
        if let Some(Some(l)) = i.controls.get().as_mut() {
            for c in l {
                match what {
                    None => c.saved = None,
                    Some((id, v)) if id == c.id => c.saved = Some(v),
                    _ => {}
                }
            }
        }
        let (dev, name, note) = (i.instance.clone(), i.name.clone(), self.note.clone());
        i.controls.again(hwnd, move || {
            let ok = super::cameras::set_default(&dev, what)
                || match what {
                    None => run_elevated("devices", &["camera-default", &dev, "reset"]),
                    Some((id, v)) => run_elevated("devices", &["camera-default", &dev, &id.to_string(), &v.to_string()]),
                };
            note.check(ok, &tf!("Couldn't save the default image settings of {0}.", name));
            super::cameras::controls(&dev)
        });
        invalidate(hwnd);
    }
    fn draw_image(&self, p: &mut Pen) {
        let Some(i) = &self.image else { return };
        p.section(&tf!("Default image settings of {0}", i.name));
        match &*i.controls.get() {
            None => p.para(tr!("Loading..."), p.t.dim),
            Some(None) => p.para(tr!("Windows can't keep default settings for this camera. Its maker's own window may have some: choose \"Driver settings\"."), p.t.dim),
            Some(Some(l)) if l.is_empty() => p.para(tr!("This camera has no image settings."), p.t.dim),
            Some(Some(l)) => {
                p.para(tr!("Every app starts with these. An app can still change them while it uses the camera."), p.t.dim);
                for c in l {
                    let v = c.saved.unwrap_or(c.range.default);
                    p.native_row(c.name, &if c.saved.is_some() { v.to_string() } else { tf!("{0} (the camera's own)", v) }, 0, Ctl::Slider(v as f64, c.range.min as f64, c.range.max as f64), true, CAM_CONTROL + c.id);
                }
                p.native_row(tr!("Reset"), tr!("Go back to the camera's own settings"), 0, Ctl::Button(tr!("Reset").into()), l.iter().any(|c| c.saved.is_some()), CAM_RESET);
            }
        }
        p.native_row(tr!("Close these settings"), "", 0, Ctl::Button(tr!("Close").into()), true, CAM_CLOSE);
    }
    fn draw_network(&self, p: &mut Pen) {
        p.section(tr!("Network cameras"));
        let busy = self.busy.lock().unwrap().clone();
        p.para(&busy, p.t.accent);
        for (i, c) in self.added.get().iter().flatten().enumerate() {
            p.native_row(&c.name, tr!("Added to this PC"), 0, Ctl::Button(tr!("Remove").into()), busy.is_empty(), CAM_ADDED + i as u32);
        }
        let looking = self.found.as_ref().is_some_and(|f| f.get().is_none());
        p.native_row(tr!("Add a network camera"), tr!("Looks for ONVIF cameras on your network"), 0, Ctl::Button(if looking { tr!("Searching...") } else { tr!("Search") }.into()), !looking && busy.is_empty(), CAM_SEARCH);
        let Some(f) = &self.found else { return };
        match &*f.get() {
            None => p.para(tr!("This can take half a minute."), p.t.dim),
            Some(None) => p.para(tr!("Windows couldn't look for cameras."), p.t.dim),
            Some(Some(l)) if l.is_empty() => p.para(tr!("No new cameras were found. Check that the camera is on, on the same network as this PC, and that ONVIF is turned on in its settings."), p.t.dim),
            Some(Some(l)) => {
                for (i, c) in l.iter().enumerate() {
                    p.native_row(&c.name, tr!("Found on the network"), 1, Ctl::Combo(tr!("Add").into()), busy.is_empty(), CAM_FOUND + i as u32);
                }
            }
        }
    }
    fn act_network(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        match id {
            CAM_SEARCH => {
                self.note.set("");
                self.found = Some(Arc::new(Load::new(hwnd, || super::cameras::network(false))));
                invalidate(hwnd);
            }
            CAM_RESET => {
                if dialogs::confirm(hwnd, tr!("Reset"), tr!("Forget the default image settings of this camera?")) {
                    self.set_image(hwnd, None);
                }
            }
            CAM_CLOSE => {
                self.image = None;
                invalidate(hwnd);
            }
            CAM_ADDED.. => {
                let Some((id, name)) = self.added.get().as_ref().and_then(|l| l.get((id - CAM_ADDED) as usize)).map(|c| (c.id.clone(), c.name.clone())) else { return };
                if dialogs::confirm(hwnd, tr!("Remove camera"), &tf!("Remove {0} from this PC?", name)) {
                    self.network(hwnd, tf!("Removing {0}...", name), move || if super::cameras::network_remove(id) { Ok(()) } else { Err(tf!("Couldn't remove {0}.", name)) });
                }
            }
            CAM_FOUND.. => {
                let Some((id, name)) = self.found.as_ref().and_then(|f| f.get().as_ref().and_then(|l| l.as_ref()).and_then(|l| l.get((id - CAM_FOUND) as usize)).map(|c| (c.id.clone(), c.name.clone()))) else { return };
                let login = match choose(hwnd, x, y, &[tr!("Add").into(), tr!("Add with a password").into()], None) {
                    Some(0) => None,
                    Some(1) => {
                        use dialogs::Field;
                        let Some(v) = dialogs::form(hwnd, &name, tr!("The user name and password of the camera itself, set in its app or web page."), vec![Field::text(tr!("User name"), ""), Field::password(tr!("Password"), "")], tr!("Add")) else { return };
                        Some((v.first().map(|v| v.text()).unwrap_or_default(), v.get(1).map(|v| v.text()).unwrap_or_default()))
                    }
                    _ => return,
                };
                self.network(hwnd, tf!("Adding {0}...", name), move || super::cameras::network_add(id, name, login));
            }
            _ => {}
        }
    }
}
fn cameras() -> Vec<Pnp> {
    // before Windows 10 1709 cameras were in the class of scanners
    let mut v = pnp(|_, c| c.eq_ignore_ascii_case("Camera") || c.eq_ignore_ascii_case("Image"));
    let real = pnp(|_, c| c.eq_ignore_ascii_case("Camera"));
    v.retain(|d| d.service.eq_ignore_ascii_case("usbvideo") || real.iter().any(|r| r.instance == d.instance));
    v.sort_by_key(|d| (d.disabled, d.name.to_lowercase()));
    v
}
/// Rusty Camera, or Windows' own.
fn open_camera(hwnd: HWND) {
    let mine = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("rusty-camera.exe").display().to_string()));
    let all = [mine.unwrap_or_default(), expand_env("%ProgramFiles%\\Rustify My Windows\\Rusty Camera\\rusty-camera.exe")];
    match all.iter().find(|p| !p.is_empty() && path_exists(p)) {
        Some(p) => shell_exec(hwnd, p, "", None, None),
        None => shell_exec(hwnd, "microsoft.windows.camera:", "", None, None),
    };
}
/// The driver's own pages (brightness, contrast, zoom...), as DirectShow shows them.
fn camera_options(hwnd: HWND, instance: &str, name: &str) -> bool {
    type Next = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> HRESULT;
    type Bind = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
    let path = instance.replace('\\', "#").to_lowercase();
    unsafe {
        let mut p: *mut c_void = std::ptr::null_mut();
        // CLSID_SystemDeviceEnum, ICreateDevEnum
        if CoCreateInstance(&iid("62be5d10-60eb-11d0-bd3b-00a0c911ce86"), std::ptr::null_mut(), CLSCTX_ALL, &iid("29840822-5b84-11d0-bd3b-00a0c911ce86"), &mut p) != 0 || p.is_null() {
            return false;
        }
        let de = Com(p);
        let mut p: *mut c_void = std::ptr::null_mut();
        let f: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void, u32) -> HRESULT = de.f(3);
        // CLSID_VideoInputDeviceCategory
        if f(de.0, &iid("860bb310-5d01-11d0-bd3b-00a0c911ce86"), &mut p, 0) != 0 || p.is_null() {
            return false;
        }
        let en = Com(p);
        loop {
            let mut p: *mut c_void = std::ptr::null_mut();
            let mut n = 0u32;
            if en.f::<Next>(3)(en.0, 1, &mut p, &mut n) != 0 || p.is_null() {
                return false;
            }
            let mk = Com(p);
            let mut p: *mut c_void = std::ptr::null_mut();
            if mk.f::<Bind>(9)(mk.0, std::ptr::null_mut(), std::ptr::null_mut(), &iid("55272a00-42cb-11ce-8135-00aa004bb851"), &mut p) != 0 || p.is_null() {
                continue;
            }
            let bag = Com(p);
            let read = |k: &str| {
                let mut v = [0u64; 3];
                let f: unsafe extern "system" fn(*mut c_void, *const u16, *mut c_void, *mut c_void) -> HRESULT = bag.f(3);
                let ok = f(bag.0, wz(k).as_ptr(), v.as_mut_ptr() as *mut c_void, std::ptr::null_mut()) == 0;
                let s = if ok && v[0] as u16 == 8 /*VT_BSTR*/ && v[1] != 0 { from_ptr(v[1] as *const u16) } else { String::new() };
                VariantClear(v.as_mut_ptr() as *mut c_void);
                s
            };
            let dev = read("DevicePath").to_lowercase();
            if !(dev.contains(&path) || dev.is_empty() && read("FriendlyName") == name) {
                continue;
            }
            let mut p: *mut c_void = std::ptr::null_mut();
            if mk.f::<Bind>(8)(mk.0, std::ptr::null_mut(), std::ptr::null_mut(), &iid("56a86895-0ad4-11ce-b03a-0020af0ba770"), &mut p) != 0 || p.is_null() {
                return false;
            }
            let filter = Com(p);
            let Some(spec) = filter.query(&iid("b196b28b-bab4-101a-b69c-00aa00341d07")) else { return false };
            let mut pages: (u32, *mut GUID) = (0, std::ptr::null_mut());
            #[repr(C)]
            struct CaUuid(u32, *mut GUID);
            let mut ca = CaUuid(0, std::ptr::null_mut());
            let f: unsafe extern "system" fn(*mut c_void, *mut CaUuid) -> HRESULT = spec.f(3);
            if f(spec.0, &mut ca) == 0 {
                pages = (ca.0, ca.1);
            }
            if pages.0 == 0 || pages.1.is_null() {
                return false;
            }
            let r = OleCreatePropertyFrame(hwnd, 0, 0, wz(name).as_ptr(), 1, &filter.0, pages.0, pages.1, 0, 0, std::ptr::null_mut());
            CoTaskMemFree(pages.1 as *mut c_void);
            return r >= 0;
        }
    }
}
impl Native for Cameras {
    fn draw(&self, p: &mut Pen) {
        self.note.draw(p);
        let g = self.list.get();
        let Some(l) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        if l.is_empty() {
            p.para(tr!("No cameras are connected to this PC."), p.t.dim);
        }
        for (title, off) in [(tr!("Connected cameras"), false), (tr!("Disabled cameras"), true)] {
            if l.iter().any(|d| d.disabled == off) {
                p.section(title);
            }
            for (i, d) in l.iter().enumerate().filter(|(_, d)| d.disabled == off) {
                let t = match d.problem {
                    0 => tr!("Connected").to_string(),
                    22 => tr!("Disabled").into(),
                    n => tf!("Not working (code {0})", n),
                };
                p.native_row(&d.name, &t, 0, Ctl::Combo(tr!("Options").into()), true, i as u32 + 1);
            }
        }
        self.draw_image(p);
        self.draw_network(p);
        p.section(tr!("Related settings"));
        for (n, d, id) in [(tr!("Camera privacy settings"), tr!("Which apps can use the camera"), "SettingsPagePrivacyWebcam"), (tr!("Windows Hello"), tr!("Sign in with your face"), "SettingsPageSignInOptions")] {
            if let Some(h) = link(id) {
                p.nav_row(n, d, 0, h);
            }
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        if id >= CAM_SEARCH {
            return self.act_network(id, hwnd, x, y);
        }
        let Some(d) = self.list.get().as_ref().and_then(|l| l.get((id as usize).wrapping_sub(1)).cloned()) else { return };
        let items: &[&str] = if d.disabled { &[tr!("Enable"), tr!("Properties")] } else { &[tr!("Open the camera"), tr!("Default image settings"), tr!("Driver settings"), tr!("Disable"), tr!("Properties")] };
        let Some(i) = choose(hwnd, x, y, &items.iter().map(|s| s.to_string()).collect::<Vec<_>>(), None) else { return };
        let verb = match items[i] {
            s if s == tr!("Open the camera") => return open_camera(hwnd),
            s if s == tr!("Properties") => return device_properties(hwnd, &d.instance),
            s if s == tr!("Default image settings") => {
                let dev = d.instance.clone();
                self.image = Some(Image { instance: d.instance, name: d.name, controls: Load::new(hwnd, move || super::cameras::controls(&dev)) });
                return invalidate(hwnd);
            }
            s if s == tr!("Driver settings") => {
                let note = self.note.clone();
                std::thread::spawn(move || {
                    com_init();
                    note.check(camera_options(hwnd, &d.instance, &d.name), &tf!("{0} has no image settings, or an app is using it.", d.name));
                    invalidate(hwnd);
                });
                return;
            }
            s if s == tr!("Disable") && !dialogs::confirm(hwnd, tr!("Disable camera"), &tf!("Disable {0}? Apps can't use it until you enable it again.", d.name)) => return,
            s if s == tr!("Disable") => "disable",
            _ => "enable",
        };
        let note = self.note.clone();
        self.list.again(hwnd, move || {
            note.check(run_elevated("devices", &["device", verb, &d.instance]), &tf!("Couldn't change {0}.", d.name));
            cameras()
        });
    }
    fn slide(&mut self, id: u32, v: f64, hwnd: HWND) {
        let to = self.image.as_ref().and_then(|i| i.controls.get().as_ref()?.as_ref()?.iter().find(|c| CAM_CONTROL + c.id == id).map(|c| (c.id, c.range.at(v))));
        if to.is_some() {
            self.set_image(hwnd, to);
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ phones
struct Phones {
    form: Form,
    list: Load<Vec<Pnp>>,
}
impl Phones {
    fn new(hwnd: HWND) -> Phones {
        let has = |name: &str| reg_keys(HKEY_CURRENT_USER, PACKAGES).iter().any(|k| k.starts_with(name));
        let mut opts = vec![];
        if has("MicrosoftWindows.CrossDevice_") {
            opts.push(reg_opt("", "", tr!("Allow this PC to access your mobile devices"), tr!("See your phone's files and use its camera"), Kind::Switch, (MOBILITY, "CrossDeviceEnabled", 0)));
        }
        opts.push(reg_opt("", "", tr!("Show me suggestions for using my mobile device with Windows"), "", Kind::Switch, (MOBILITY, "OptedIn", 0)));
        let mut form = Form::new(hwnd, opts, true).links(&[(tr!("Resume"), tr!("Continue on this PC what you started on your phone"), "SettingsPageResume"), (tr!("Start"), tr!("Show your mobile device in Start"), "SettingsPageStart")]);
        if has("Microsoft.YourPhone_") {
            form.links.insert(0, (tr!("Phone Link").into(), tr!("Add and manage your phones: messages, calls, notifications, photos").into(), open("ms-phone:")));
        }
        Phones { form, list: Load::new(hwnd, || pnp(|_, c| c.eq_ignore_ascii_case("WPD"))) }
    }
}
impl Native for Phones {
    fn draw(&self, p: &mut Pen) {
        self.form.draw(p);
        let g = self.list.get();
        if let Some(l) = g.as_ref().filter(|l| !l.is_empty()) {
            p.section(tr!("Connected with a cable"));
            for (i, d) in l.iter().enumerate() {
                p.native_row(&d.name, &d.maker, 0, Ctl::Button(tr!("Properties").into()), true, FORM_END + i as u32);
            }
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        if id < FORM_END {
            return self.form.act(id, hwnd, x, y);
        }
        if let Some(d) = self.list.get().as_ref().and_then(|l| l.get((id - FORM_END) as usize)) {
            device_properties(hwnd, &d.instance);
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ AutoPlay
/// A kind of media or a device: what it does, and what it could do.
struct Media {
    sec: &'static str,
    /// Key under UserChosenExecuteHandlers.
    event: String,
    name: String,
    current: String,
    /// (handler, text)
    choices: Vec<(String, String)>,
}
struct AutoPlay {
    data: Load<(bool, Vec<Media>)>,
}
pub const CHOSEN: [&str; 2] = ["UserChosenExecuteHandlers", "EventHandlersDefaultSelection"];

fn handler_text(h: &str) -> Option<String> {
    let known = match h {
        "MSOpenFolder" => tr!("Open folder to view files (File Explorer)"),
        "MSPromptEachTime" => tr!("Ask me every time"),
        "MSTakeNoAction" => tr!("Take no action"),
        "MSWPDShellNamespaceHandler" => tr!("Open device to view files (File Explorer)"),
        _ => "",
    };
    if !known.is_empty() {
        return Some(known.into());
    }
    let key = format!("{AUTOPLAY}\\Handlers\\{h}");
    let get = |v: &str| [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].iter().find_map(|r| reg_get_string(*r, &key, v)).map(|s| catalog::indirect_string(&s)).filter(|s| !s.is_empty());
    let action = get("Action")?;
    Some(get("Provider").map_or(action.clone(), |p| format!("{action} ({p})")))
}
/// The programs registered for an event, then the choices that are always there.
pub fn choices(events: &[String], always: &[&str]) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = vec![];
    let named = events.iter().flat_map(|e| [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].map(|r| reg_values(r, &format!("{AUTOPLAY}\\EventHandlers\\{e}"), false))).flatten().map(|x| x.0);
    for h in named.chain(always.iter().map(|s| s.to_string())) {
        if !h.is_empty() && !v.iter().any(|x| x.0 == h) {
            if let Some(t) = handler_text(&h) {
                v.push((h, t));
            }
        }
    }
    v
}
fn autoplay() -> (bool, Vec<Media>) {
    const ALWAYS: [&str; 3] = ["MSOpenFolder", "MSPromptEachTime", "MSTakeNoAction"];
    const DRIVES: &str = "Choose AutoPlay defaults";
    const DISC: &str = "Discs";
    let current = |e: &str| CHOSEN.iter().find_map(|k| reg_get_string(HKEY_CURRENT_USER, &format!("{AUTOPLAY}\\{k}\\{e}"), "").filter(|s| !s.is_empty())).unwrap_or_default();
    let mut v = vec![];
    let mut add = |sec, event: &str, name: &str, from: Vec<String>, always: &[&str]| v.push(Media { sec, event: event.into(), name: name.into(), current: current(event), choices: choices(&from, always) });
    add(DRIVES, "StorageOnArrival", tr!("Removable drive"), vec!["StorageOnArrival".into()], &ALWAYS);
    add(DRIVES, "CameraAlternate\\ShowPicturesOnArrival", tr!("Memory card"), vec!["ShowPicturesOnArrival".into()], &ALWAYS);
    let devices = format!("{AUTOPLAY}\\KnownDevices");
    let sources: Vec<String> = reg_keys(HKEY_LOCAL_MACHINE, &format!("{AUTOPLAY}\\EventHandlers\\WPD\\Source")).into_iter().map(|k| format!("WPD\\Source\\{k}")).collect();
    for k in reg_keys(HKEY_CURRENT_USER, &devices) {
        if let Some(label) = reg_get_string(HKEY_CURRENT_USER, &format!("{devices}\\{k}"), "Label").filter(|l| !l.is_empty()) {
            add(DRIVES, &k, &label, sources.clone(), &["MSWPDShellNamespaceHandler", "MSPromptEachTime", "MSTakeNoAction"]);
        }
    }
    for (e, n) in [("ShowPicturesOnArrival", tr!("Pictures")), ("PlayVideoFilesOnArrival", tr!("Videos")), ("PlayMusicFilesOnArrival", tr!("Music")), ("MixedContentOnArrival", tr!("Mixed content"))] {
        add(tr!("Types of files on a drive or card"), e, n, vec![e.into()], &ALWAYS);
    }
    let optical = (0..26).any(|i| unsafe { GetLogicalDrives() & 1 << i != 0 && GetDriveTypeW(wz(&format!("{}:\\", (b'A' + i as u8) as char)).as_ptr()) == 5 });
    if optical {
        for (e, n) in [("PlayDVDMovieOnArrival", tr!("DVD movie")), ("PlayEnhancedDVDOnArrival", tr!("Enhanced DVD movie")), ("PlayDVDAudioOnArrival", tr!("DVD audio")), ("HandleDVDBurningOnArrival", tr!("Blank DVD")), ("PlayCDAudioOnArrival", tr!("Audio CD")), ("PlayEnhancedCDOnArrival", tr!("Enhanced audio CD")), ("HandleCDBurningOnArrival", tr!("Blank CD")), ("PlayVideoCDMovieOnArrival", tr!("Video CD")), ("PlaySuperVideoCDMovieOnArrival", tr!("Super Video CD")), ("PlayBluRayOnArrival", tr!("Blu-ray disc movie")), ("HandleBDBurningOnArrival", tr!("Blank Blu-ray disc"))] {
            let always: &[&str] = if n.starts_with("Blank") { &ALWAYS[1..] } else { &ALWAYS };
            add(DISC, e, n, vec![e.into()], always);
        }
    }
    (reg_get_dword(HKEY_CURRENT_USER, AUTOPLAY, "DisableAutoplay").unwrap_or(0) == 0, v)
}
impl Native for AutoPlay {
    fn draw(&self, p: &mut Pen) {
        let g = self.data.get();
        let Some((on, v)) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        p.native_row(tr!("Use AutoPlay for all media and devices"), "", 0, Ctl::Switch(*on), true, 1);
        let mut sec = "";
        for (i, m) in v.iter().enumerate() {
            if m.sec != sec {
                sec = m.sec;
                p.section(sec);
            }
            let t = m.choices.iter().find(|c| c.0 == m.current).map(|c| c.1.clone()).unwrap_or_else(|| tr!("Choose a default").into());
            p.native_row(&m.name, "", 0, Ctl::Combo(t), true, 10 + i as u32);
        }
        if let Some(h) = link("SettingsPageAppsDefaults") {
            p.section(tr!("Related settings"));
            p.nav_row(tr!("Default apps"), "", 0, h);
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        if id == 1 {
            let on = self.data.get().as_ref().is_some_and(|d| d.0);
            return self.data.again(hwnd, move || {
                reg_set_dword(HKEY_CURRENT_USER, AUTOPLAY, "DisableAutoplay", on as u32);
                autoplay()
            });
        }
        let Some((event, current, list)) = self.data.get().as_ref().and_then(|d| d.1.get((id as usize).wrapping_sub(10))).map(|m| (m.event.clone(), m.current.clone(), m.choices.clone())) else { return };
        let mut names = vec![tr!("Choose a default").to_string()];
        names.extend(list.iter().map(|c| c.1.clone()));
        let now = list.iter().position(|c| c.0 == current).map_or(0, |i| i + 1);
        let Some(i) = choose(hwnd, x, y, &names, Some(now)) else { return };
        self.data.again(hwnd, move || {
            for k in CHOSEN {
                let key = format!("{AUTOPLAY}\\{k}\\{event}");
                match i.checked_sub(1).and_then(|i| list.get(i)) {
                    Some(c) => reg_set_string(HKEY_CURRENT_USER, &key, "", &c.0),
                    None => reg_delete_tree(HKEY_CURRENT_USER, &key),
                };
            }
            autoplay()
        });
    }
    fn replaces(&self) -> bool {
        true
    }
}
