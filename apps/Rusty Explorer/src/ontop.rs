//! Always on top (Win+Ctrl+T): keeps a window over the others, with a border around it.
use crate::gfx::{self, sc};
use crate::notify;
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};

const BORDER_CLASS: &str = "BS_TopBorder";
const WAKE: u32 = WM_APP + 970;
const CHANGED: u32 = WM_APP + 971;
const TICK: usize = 1;
const SWP_ASYNCWINDOWPOS: u32 = 0x4000;
const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;
const WDA_EXCLUDEFROMCAPTURE: u32 = 0x11;
const LWA_ALPHA: u32 = 2;
const RGN_DIFF: i32 = 4;

#[link(name = "user32")]
extern "system" {
    fn SetWinEventHook(first: u32, last: u32, module: HMODULE, callback: unsafe extern "system" fn(isize, u32, HWND, i32, i32, u32, u32), pid: u32, thread: u32, flags: u32) -> isize;
    fn UnhookWinEvent(hook: isize) -> BOOL;
    fn SetWindowDisplayAffinity(hwnd: HWND, affinity: u32) -> BOOL;
}
#[link(name = "gdi32")]
extern "system" {
    fn CombineRgn(dst: HRGN, src1: HRGN, src2: HRGN, mode: i32) -> i32;
}
#[link(name = "winmm")]
extern "system" {
    fn PlaySoundW(sound: *const u16, module: HMODULE, flags: u32) -> BOOL;
}

static COMMANDS: OnceLock<mpsc::Sender<Command>> = OnceLock::new();
static CONTROL: AtomicIsize = AtomicIsize::new(0);
static PINNED: Mutex<Vec<HWND>> = Mutex::new(Vec::new());

enum Command {
    Toggle(HWND),
}

#[derive(Clone, PartialEq)]
struct Settings {
    on: bool,
    border: bool,
    width: i32,
    color: String,
    opacity: i32,
    round: bool,
    games: bool,
    excluded: Vec<String>,
    sound: bool,
    accent: COLORREF,
}
impl Settings {
    fn read() -> Settings {
        let c = crate::config::snapshot();
        Settings {
            on: c.top_on,
            border: c.top_border,
            width: c.top_width as i32,
            color: c.top_color.clone(),
            opacity: c.top_opacity as i32,
            round: c.top_round,
            games: c.top_games,
            excluded: c.top_excluded.clone(),
            sound: c.top_sound,
            accent: gfx::theme().accent,
        }
    }
    fn color(&self) -> COLORREF {
        let s = self.color.trim().trim_start_matches('#');
        if s.len() == 6 {
            if let Ok(v) = u32::from_str_radix(s, 16) {
                return gfx::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
            }
        }
        self.accent
    }
    fn excludes(&self, exe: &str) -> bool {
        self.excluded.iter().any(|s| s.eq_ignore_ascii_case(exe))
    }
}

struct Pin {
    window: HWND,
    border: HWND,
    hook: isize,
    /// Size, thickness and roundness the border was cut for.
    cut: (i32, i32, i32, bool),
}
struct Control {
    rx: mpsc::Receiver<Command>,
    pins: Vec<Pin>,
    settings: Settings,
}
struct Border;

fn sound(pin: bool) {
    let alias = if pin { "SystemAsterisk" } else { "SystemDefault" };
    // SND_ASYNC | SND_NODEFAULT | SND_ALIAS | SND_SYSTEM
    unsafe { PlaySoundW(wz(alias).as_ptr(), 0, 0x1 | 0x2 | 0x10000 | 0x200000) };
}

fn visible_frame(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut c_void, std::mem::size_of::<RECT>() as u32) < 0 {
            GetWindowRect(h, &mut r);
        }
    }
    r
}

fn border_shape(h: HWND, w: i32, height: i32, thick: i32, round: bool, dpi: u32) {
    unsafe {
        let radius = if round { sc(8, dpi).min(w / 2).min(height / 2) } else { 0 };
        let outer = if radius > 0 {
            CreateRoundRectRgn(0, 0, w, height, radius * 2, radius * 2)
        } else {
            CreateRectRgn(0, 0, w, height)
        };
        let inner = if radius > thick {
            CreateRoundRectRgn(thick, thick, w - thick, height - thick, (radius - thick) * 2, (radius - thick) * 2)
        } else {
            CreateRectRgn(thick, thick, w - thick, height - thick)
        };
        if outer != 0 && inner != 0 {
            CombineRgn(outer, outer, inner, RGN_DIFF);
            SetWindowRgn(h, outer, 1);
        } else if outer != 0 {
            DeleteObject(outer);
        }
        if inner != 0 {
            DeleteObject(inner);
        }
    }
}

unsafe extern "system" fn event_hook(_hook: isize, event: u32, window: HWND, object: i32, child: i32, _thread: u32, _time: u32) {
    if object == 0 && child == 0 {
        let h = CONTROL.load(Ordering::Relaxed);
        if h != 0 {
            PostMessageW(h, CHANGED, event as usize, window);
        }
    }
}

/// The shell starts this controller on a thread with its own WinEvent message loop.
pub fn start() {
    COMMANDS.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            register_class::<Control>("BS_TopControl", 0, IDC_ARROW);
            register_class::<Border>(BORDER_CLASS, 0, IDC_ARROW);
            let ctl = Control { rx, pins: Vec::new(), settings: Settings::read() };
            let h = create_window(ctl, "BS_TopControl", "", 0, 0, 0, 0, 0, 0, HWND_MESSAGE);
            if h != 0 {
                CONTROL.store(h, Ordering::Release);
                unsafe { SetTimer(h, TICK, 1000, std::ptr::null()) };
                message_loop();
                CONTROL.store(0, Ordering::Release);
            }
        });
        tx
    });
}

/// Pin this window, or let it go. Called on the shell's taskbar thread.
pub fn toggle(window: HWND) {
    start();
    if let Some(tx) = COMMANDS.get() {
        if tx.send(Command::Toggle(window)).is_ok() {
            let h = CONTROL.load(Ordering::Acquire);
            if h != 0 {
                unsafe { PostMessageW(h, WAKE, 0, 0) };
            }
        }
    }
}

/// The shell ends: its windows are like the others again.
pub fn stop() {
    for h in std::mem::take(&mut *PINNED.lock().unwrap()) {
        unsafe { SetWindowPos(h, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS) };
    }
}

impl Control {
    fn remove(&mut self, i: usize) {
        let pin = self.pins.remove(i);
        PINNED.lock().unwrap().retain(|&h| h != pin.window);
        unsafe {
            if pin.hook != 0 {
                UnhookWinEvent(pin.hook);
            }
            if pin.border != 0 {
                DestroyWindow(pin.border);
            }
            if IsWindow(pin.window) != 0 {
                SetWindowPos(pin.window, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
            }
        }
    }
    fn clear(&mut self) {
        while !self.pins.is_empty() {
            self.remove(self.pins.len() - 1);
        }
    }
    fn border(&mut self, i: usize) {
        let pin = &mut self.pins[i];
        let h = pin.window;
        unsafe {
            if IsWindow(h) == 0 {
                return;
            }
            let mut cloaked = 0u32;
            let hidden = IsWindowVisible(h) == 0
                || IsIconic(h) != 0
                || DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut c_void, 4) >= 0 && cloaked != 0;
            if hidden || !self.settings.border || self.settings.opacity <= 0 {
                if pin.border != 0 {
                    ShowWindow(pin.border, SW_HIDE);
                }
                return;
            }
            let r = visible_frame(h);
            if r.right <= r.left || r.bottom <= r.top {
                return;
            }
            let dpi = dpi_of(h);
            let thick = sc(self.settings.width.max(1), dpi).max(1);
            let (x, y) = (r.left - thick, r.top - thick);
            let (w, height) = (r.right - r.left + 2 * thick, r.bottom - r.top + 2 * thick);
            if pin.border == 0 {
                pin.border = create_window(Border, BORDER_CLASS, "", WS_POPUP, WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, x, y, w, height, 0);
                if pin.border == 0 {
                    return;
                }
                SetWindowDisplayAffinity(pin.border, WDA_EXCLUDEFROMCAPTURE);
            }
            SetLayeredWindowAttributes(pin.border, 0, (self.settings.opacity.clamp(0, 100) * 255 / 100) as u8, LWA_ALPHA);
            let cut = (w, height, thick, self.settings.round && IsZoomed(h) == 0);
            if pin.cut != cut {
                pin.cut = cut;
                border_shape(pin.border, w, height, thick, cut.3, dpi);
            }
            let above = GetWindow(h, 3 /*GW_HWNDPREV*/);
            let after = if above == pin.border { GetWindow(pin.border, 3) } else { above };
            SetWindowPos(pin.border, if after == 0 { HWND_TOPMOST } else { after }, x, y, w, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            invalidate(pin.border);
        }
    }
    fn toggle(&mut self, window: HWND) {
        self.settings = Settings::read();
        let h = unsafe { GetAncestor(window, GA_ROOT) };
        if h == 0 {
            return;
        }
        if let Some(i) = self.pins.iter().position(|p| p.window == h) {
            self.remove(i);
            if self.settings.sound {
                sound(false);
            }
            return;
        }
        if !self.settings.on || unsafe { IsWindow(h) } == 0 {
            return;
        }
        let class = class_name(h);
        if h == crate::desktop::hwnd()
            || matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | BORDER_CLASS | "BS_TopControl")
        {
            return;
        }
        let pid = window_pid(h);
        if pid == unsafe { GetCurrentProcessId() } && !crate::app::windows().contains(&h) {
            return;
        }
        let ex = unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 };
        if ex & WS_EX_TOPMOST != 0 {
            return;
        }
        let mon = monitor_info_of(h);
        if !self.settings.games && crate::taskbar::is_fullscreen(h, &mon.rcMonitor) {
            return;
        }
        if let Some(path) = process_path(pid) {
            if self.settings.excludes(file_name(&path)) {
                return;
            }
        }
        let ok = unsafe { SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS) };
        if ok == 0 {
            notify::send_warning(
                tr!("Always on top"),
                tr!("This window runs as administrator. Run Rusty Explorer as administrator to pin it."),
                "Always on top",
                notify::Action::None,
            );
            return;
        }
        let hook = unsafe { SetWinEventHook(3 /*EVENT_SYSTEM_FOREGROUND*/, 0x800B /*EVENT_OBJECT_LOCATIONCHANGE*/, 0, event_hook, pid, 0, 0 /*WINEVENT_OUTOFCONTEXT*/) };
        self.pins.push(Pin { window: h, border: 0, hook, cut: Default::default() });
        PINNED.lock().unwrap().push(h);
        self.border(self.pins.len() - 1);
        if self.settings.sound {
            sound(true);
        }
    }
    fn commands(&mut self) {
        while let Ok(command) = self.rx.try_recv() {
            match command {
                Command::Toggle(h) => self.toggle(h),
            }
        }
    }
}

impl Wnd for Control {
    fn handle(&mut self, hwnd: HWND, msg: u32, _wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CREATE | WAKE => {
                self.commands();
                Some(0)
            }
            CHANGED => {
                if let Some(i) = self.pins.iter().position(|p| p.window == lp) {
                    if unsafe { IsWindow(lp) } == 0 {
                        self.remove(i);
                    } else {
                        self.border(i);
                    }
                }
                Some(0)
            }
            WM_TIMER => {
                if self.pins.is_empty() {
                    return Some(0);
                }
                let next = Settings::read();
                if next != self.settings {
                    self.settings = next;
                    if !self.settings.on {
                        self.clear();
                    } else {
                        for i in 0..self.pins.len() {
                            self.border(i);
                        }
                    }
                }
                let mut i = self.pins.len();
                while i > 0 {
                    i -= 1;
                    if unsafe { IsWindow(self.pins[i].window) } == 0 {
                        self.remove(i);
                    }
                }
                Some(0)
            }
            WM_DESTROY => {
                unsafe {
                    KillTimer(hwnd, TICK);
                    PostQuitMessage(0);
                }
                Some(0)
            }
            _ => None,
        }
    }
}

impl Wnd for Border {
    fn handle(&mut self, hwnd: HWND, msg: u32, _wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => {
                unsafe {
                    let mut ps: PAINTSTRUCT = zeroed();
                    let dc = BeginPaint(hwnd, &mut ps);
                    let color = Settings::read().color();
                    gfx::fill(dc, &client_rect(hwnd), color);
                    EndPaint(hwnd, &ps);
                }
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_NCHITTEST => Some(-1 /*HTTRANSPARENT*/),
            _ => None,
        }
    }
}

