//! Focus-free indicator for volume and laptop brightness keys.
use crate::gfx::{self, g, sc, Fonts};
use crate::quick::pal;
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};

const CHANGE: u32 = WM_APP + 0x39;
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static MIC_KEYS: std::sync::OnceLock<std::sync::mpsc::Sender<()>> = std::sync::OnceLock::new();

struct Osd {
    bright: bool,
    mic: bool,
    level: u8,
    muted: bool,
    born: Instant,
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    x: i32,
    y: i32,
}

fn percent(level: f32) -> u8 {
    if level.is_finite() {
        (level.clamp(0.0, 1.0) * 100.0).round() as u8
    } else {
        0
    }
}

/// A game that has the screen for itself: a window over it may minimize it.
fn game() -> bool {
    #[link(name = "shell32")]
    extern "system" {
        fn SHQueryUserNotificationState(state: *mut i32) -> HRESULT;
    }
    let mut state = 0;
    unsafe { SHQueryUserNotificationState(&mut state) == 0 && state == 3 /*QUNS_RUNNING_D3D_FULL_SCREEN*/ }
}

impl Osd {
    fn changed(&mut self, hwnd: HWND, wp: WPARAM, lp: LPARAM) {
        if !crate::config::snapshot().osd {
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
                KillTimer(hwnd, 1);
            }
            return;
        }
        let mi = monitor_info_in_use();
        if game() {
            unsafe {
                ShowWindow(hwnd, SW_HIDE);
                KillTimer(hwnd, 1);
            }
            return;
        }
        self.bright = wp & 0x100 != 0;
        self.mic = wp & 0x200 != 0;
        self.level = (wp & 0xff) as u8;
        self.muted = lp != 0;
        let m = unsafe {
            MonitorFromPoint(
                POINT {
                    x: (mi.rcMonitor.left + mi.rcMonitor.right) / 2,
                    y: (mi.rcMonitor.top + mi.rcMonitor.bottom) / 2,
                },
                MONITOR_DEFAULTTONEAREST,
            )
        };
        let (mut dx, mut dy) = (96, 96);
        unsafe {
            GetDpiForMonitor(m, 0, &mut dx, &mut dy);
        }
        self.dpi = dx.max(96);
        self.fonts = Fonts::new(self.dpi);
        let (w, h) = (sc(240, self.dpi), sc(64, self.dpi));
        self.x = (mi.rcMonitor.left + mi.rcMonitor.right - w) / 2;
        self.y = mi.rcWork.bottom - h - sc(16, self.dpi);
        // a key held down keeps it where it is: only the first time it comes up
        let there = unsafe { IsWindowVisible(hwnd) } != 0;
        let now = Instant::now();
        self.born = if there { now.checked_sub(Duration::from_millis(160)).unwrap_or(now) } else { now };
        unsafe {
            SetWindowPos(hwnd, HWND_TOPMOST, self.x, self.y + if there || !animations() { 0 } else { sc(8, self.dpi) }, w, h, SWP_NOACTIVATE);
            let region = CreateRoundRectRgn(0, 0, w + 1, h + 1, sc(16, self.dpi), sc(16, self.dpi));
            if region != 0 && SetWindowRgn(hwnd, region, 0) == 0 {
                DeleteObject(region);
            }
            SetLayeredWindowAttributes(hwnd, 0, if animations() && !there { 0 } else { 255 }, 2);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetTimer(hwnd, 1, if animations() { 16 } else { 250 }, std::ptr::null());
        }
        invalidate(hwnd);
    }
}

impl Wnd for Osd {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            CHANGE => {
                self.changed(hwnd, wp, lp);
                Some(0)
            }
            WM_PAINT => {
                let level = self.level;
                let bright = self.bright;
                let mic = self.mic;
                let muted = self.muted;
                let dpi = self.dpi;
                let fonts = (self.fonts.ui, self.fonts.icon);
                gfx::paint(hwnd, &mut self.bb, |dc, r| draw(dc, r, level, bright, mic, muted, dpi, fonts));
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_NCHITTEST => Some(-1), // HTTRANSPARENT
            WM_MOUSEACTIVATE => Some(MA_NOACTIVATE),
            WM_TIMER if wp == 1 => {
                let elapsed = self.born.elapsed();
                if elapsed >= Duration::from_millis(2000) {
                    unsafe {
                        ShowWindow(hwnd, SW_HIDE);
                        KillTimer(hwnd, 1);
                    }
                } else if animations() {
                    let ms = elapsed.as_millis() as i32;
                    let alpha = if ms < 160 {
                        ms * 255 / 160
                    } else if ms > 1800 {
                        (2000 - ms) * 255 / 200
                    } else {
                        255
                    };
                    let rise = if ms < 160 { (160 - ms) * sc(8, self.dpi) / 160 } else { 0 };
                    unsafe {
                        SetLayeredWindowAttributes(hwnd, 0, alpha.clamp(0, 255) as u8, 2);
                        SetWindowPos(hwnd, 0, self.x, self.y + rise, 0, 0, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE);
                    }
                }
                Some(0)
            }
            WM_DESTROY => {
                unsafe {
                    KillTimer(hwnd, 1);
                }
                WINDOW.store(0, Ordering::Release);
                Some(0)
            }
            _ => None,
        }
    }
}

fn draw(dc: HDC, r: RECT, level: u8, bright: bool, mic: bool, muted: bool, dpi: u32, fonts: (HFONT, HFONT)) {
    let t = gfx::theme();
    let p = pal(&t);
    let s = |v| sc(v, dpi);
    gfx::fill(dc, &r, p.card);
    gfx::round_frame(dc, &r, s(8), t.border);
    let icon = if bright {
        '\u{E706}'
    } else if mic && muted {
        g::MUTE
    } else if mic {
        '\u{E720}'
    } else if muted {
        g::MUTE
    } else if level == 0 {
        g::VOLUME0
    } else if level < 34 {
        g::VOLUME1
    } else if level < 67 {
        g::VOLUME2
    } else {
        g::VOLUME3
    };
    gfx::text(
        dc,
        &icon.to_string(),
        &gfx::rc(s(16), s(10), s(48), s(54)),
        t.text,
        fonts.1,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    let track = gfx::rc(s(61), s(29), r.right - s(49), s(35));
    gfx::round_fill(dc, &track, s(3), p.button);
    let fill = gfx::rc(
        track.left,
        track.top,
        track.left + gfx::width(&track) * level as i32 / 100,
        track.bottom,
    );
    gfx::round_fill(dc, &fill, s(3), p.on);
    gfx::text(
        dc,
        &level.to_string(),
        &gfx::rc(r.right - s(46), s(12), r.right - s(9), s(52)),
        t.text,
        fonts.0,
        DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
    );
}

/// Create the one hidden indicator on the shell thread; WMI waits on its own thread.
pub fn start() {
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Osd>("RE_Osd", 0, IDC_ARROW));
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let state = Osd {
        bright: false,
        mic: false,
        level: 0,
        muted: false,
        born: Instant::now(),
        dpi,
        fonts: Fonts::new(dpi),
        bb: Default::default(),
        x: 0,
        y: 0,
    };
    let h = create_window(
        state,
        "RE_Osd",
        "",
        WS_POPUP,
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
        0,
        0,
        1,
        1,
        0,
    );
    if h != 0 {
        WINDOW.store(h, Ordering::Release);
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = MIC_KEYS.set(tx);
        std::thread::spawn(move || watch_microphone(rx));
        std::thread::spawn(watch_brightness);
    }
}

/// APPCOMMAND_MICROPHONE_VOLUME_MUTE is left to the shell on some keyboards.
pub fn microphone_key() {
    if let Some(tx) = MIC_KEYS.get() {
        let _ = tx.send(());
    }
}

fn watch_microphone(rx: std::sync::mpsc::Receiver<()>) {
    unsafe {
        if CoInitializeEx(std::ptr::null_mut(), 0) < 0 {
            return;
        }
        for () in rx {
            if let Some(endpoint) = crate::audio::core::Endpoint::default(crate::audio::core::CAPTURE) {
                if let Some((_, muted)) = endpoint.get() {
                    endpoint.set_mute(!muted);
                    if let Some((level, muted)) = endpoint.get() {
                        let h = WINDOW.load(Ordering::Acquire);
                        if h != 0 {
                            PostMessageW(h, CHANGE, 0x200 | percent(level) as usize, muted as isize);
                        }
                    }
                }
            }
        }
        crate::audio::core::release_thread();
        CoUninitialize();
    }
}

/// The volume changed with a key: `level` is 0 to 1.
pub fn volume(level: f32, muted: bool) {
    let h = WINDOW.load(Ordering::Acquire);
    if h != 0 {
        unsafe {
            PostMessageW(h, CHANGE, percent(level) as usize, muted as isize);
        }
    }
}

fn brightness(level: u8) {
    // A screen that follows the light of the room goes one by one; a key takes bigger steps.
    static LAST: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(255);
    let last = LAST.swap(level, Ordering::Relaxed);
    if last != 255 && last.abs_diff(level) < 3 {
        return;
    }
    let h = WINDOW.load(Ordering::Acquire);
    if h != 0 {
        unsafe {
            PostMessageW(h, CHANGE, 0x100 | level.min(100) as usize, 0);
        }
    }
}

#[repr(C)]
struct Variant {
    vt: u16,
    reserved: [u16; 3],
    value: u64,
    more: u64,
}

#[link(name = "oleaut32", kind = "raw-dylib")]
extern "system" {
    fn SysAllocString(s: *const u16) -> *mut u16;
    fn SysFreeString(s: *mut u16);
    fn VariantClear(v: *mut c_void) -> HRESULT;
}
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoSetProxyBlanket(
        proxy: *mut c_void,
        authn: u32,
        authz: u32,
        principal: *const u16,
        level: u32,
        imp: u32,
        auth: *mut c_void,
        caps: u32,
    ) -> HRESULT;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn FreeLibrary(module: HMODULE) -> BOOL;
}
struct Bstr(*mut u16);
impl Bstr {
    fn new(s: &str) -> Self {
        Self(unsafe { SysAllocString(wz(s).as_ptr()) })
    }
}
impl Drop for Bstr {
    fn drop(&mut self) {
        unsafe {
            SysFreeString(self.0);
        }
    }
}

fn watch_brightness() {
    unsafe {
        let dll = LoadLibraryW(wz("wbemprox.dll").as_ptr());
        if dll == 0 {
            return;
        }
        if CoInitializeEx(std::ptr::null_mut(), 0) >= 0 {
            let _ = std::panic::catch_unwind(wmi_events);
            CoUninitialize();
        }
        FreeLibrary(dll);
    }
}

fn wmi_events() {
    const LOCATOR: GUID = guid(0x4590F811, 0x1D3A, 0x11D0, [0x89, 0x1F, 0, 0xAA, 0, 0x4B, 0x2E, 0x24]);
    const ILOCATOR: GUID = guid(0xDC12A687, 0x737F, 0x11CF, [0x88, 0x4D, 0, 0xAA, 0, 0x4B, 0x2E, 0x24]);
    unsafe {
        let mut o: *mut c_void = std::ptr::null_mut();
        if CoCreateInstance(&LOCATOR, std::ptr::null_mut(), 1, &ILOCATOR, &mut o) < 0 || o.is_null() {
            return;
        }
        let locator = Com(o);
        let connect: unsafe extern "system" fn(
            *mut c_void,
            *const u16,
            *const u16,
            *const u16,
            *const u16,
            i32,
            *const u16,
            *mut c_void,
            *mut *mut c_void,
        ) -> HRESULT = locator.f(3);
        let ns = Bstr::new("root\\WMI");
        o = std::ptr::null_mut();
        if connect(
            locator.0,
            ns.0,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            std::ptr::null(),
            std::ptr::null_mut(),
            &mut o,
        ) < 0
            || o.is_null()
        {
            return;
        }
        let svc = Com(o);
        CoSetProxyBlanket(svc.0, 10, 0, std::ptr::null(), 3, 3, std::ptr::null_mut(), 0);
        let exec: unsafe extern "system" fn(*mut c_void, *const u16, *const u16, i32, *mut c_void, *mut *mut c_void) -> HRESULT = svc.f(22);
        let (lang, query) = (Bstr::new("WQL"), Bstr::new("SELECT * FROM WmiMonitorBrightnessEvent"));
        o = std::ptr::null_mut();
        if exec(svc.0, lang.0, query.0, 0x30, std::ptr::null_mut(), &mut o) < 0 || o.is_null() {
            return;
        }
        let events = Com(o);
        let next: unsafe extern "system" fn(*mut c_void, i32, u32, *mut *mut c_void, *mut u32) -> HRESULT = events.f(4);
        loop {
            o = std::ptr::null_mut();
            let mut n = 0;
            if next(events.0, -1, 1, &mut o, &mut n) < 0 {
                break;
            }
            if n == 0 || o.is_null() {
                continue;
            }
            let event = Com(o);
            let get: unsafe extern "system" fn(*mut c_void, *const u16, i32, *mut Variant, *mut i32, *mut i32) -> HRESULT = event.f(4);
            let mut value = Variant {
                vt: 0,
                reserved: [0; 3],
                value: 0,
                more: 0,
            };
            if get(
                event.0,
                wz("Brightness").as_ptr(),
                0,
                &mut value,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) >= 0
            {
                if value.vt == 17 {
                    brightness(value.value as u8);
                }
                VariantClear(&mut value as *mut _ as *mut c_void);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::percent;
    #[test]
    fn levels_are_bounded_and_rounded() {
        assert_eq!(percent(-1.0), 0);
        assert_eq!(percent(0.495), 50);
        assert_eq!(percent(1.5), 100);
        assert_eq!(percent(f32::NAN), 0);
    }

    #[test]
    #[ignore]
    fn preview() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "\\osd-preview.png");
        unsafe {
            assert!(super::CoInitializeEx(std::ptr::null_mut(), 0) >= 0);
        }
        let fonts = super::Fonts::new(96);
        super::gfx::draw_to_png(path, 240, 64, |dc, r| {
            super::draw(dc, r, 62, false, false, false, 96, (fonts.ui, fonts.icon));
        });
        assert!(std::path::Path::new(path).exists());
        unsafe {
            super::CoUninitialize();
        }
    }
}
