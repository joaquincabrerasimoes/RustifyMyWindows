//! The slide on the GPU, with DirectComposition: the picture goes to the graphics card
//! once, with the curve it moves along, and Windows' compositor moves it at every
//! refresh of the screen, whatever its rate. Nothing of ours runs in between.
//!
//! The Direct3D device is made once, by `warm`, on a thread: until it is ready, and where
//! there is none, `new` gives `None` and the slide is drawn by the processor.
use super::{Path, Pic};
use crate::sys::*;
use crate::util::*;
use crate::{config, gfx};
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex};

type This = *mut c_void;

const IID_DXGI_DEVICE: GUID = guid(0x54EC77FA, 0x1377, 0x44E6, [0x8C, 0x32, 0x88, 0xFD, 0x5F, 0x44, 0xC8, 0x4C]);
const IID_TEXTURE2D: GUID = guid(0x6F15AAF2, 0xD208, 0x4E89, [0x9A, 0xB4, 0x48, 0x95, 0x35, 0xD3, 0x4F, 0x9C]);
const IID_DCOMP_DEVICE: GUID = guid(0xC37EA93A, 0xE7AA, 0x450D, [0xB1, 0x6F, 0x97, 0x46, 0xCB, 0x04, 0x07, 0xF3]);

const WS_EX_NOREDIRECTIONBITMAP: u32 = 0x0020_0000;

type Boost = unsafe extern "system" fn(BOOL) -> HRESULT;

struct Gpu {
    /// ID3D11DeviceContext: one thread at a time.
    context: Mutex<Com>,
    /// IDCompositionDevice.
    comp: Com,
    /// DCompositionBoostCompositorClock (Windows 11).
    boost: Option<Boost>,
}
unsafe impl Send for Gpu {}
unsafe impl Sync for Gpu {}

enum Device {
    Unasked,
    Coming,
    Ready(Arc<Gpu>),
    Missing,
}
static DEVICE: Mutex<Device> = Mutex::new(Device::Unasked);

/// Make the device ready, on a thread (the first one takes the driver a moment).
pub fn warm() {
    {
        let mut d = DEVICE.lock().unwrap();
        if !matches!(*d, Device::Unasked) {
            return;
        }
        *d = Device::Coming;
    }
    std::thread::spawn(|| {
        let g = unsafe { device() };
        debug!("panels slide on the {}", if g.is_some() { "GPU" } else { "processor" });
        *DEVICE.lock().unwrap() = g.map_or(Device::Missing, |g| Device::Ready(Arc::new(g)));
    });
}

unsafe fn export<F: Copy>(dll: &str, name: &std::ffi::CStr) -> Option<F> {
    let lib = LoadLibraryW(wz(dll).as_ptr());
    if lib == 0 {
        return None;
    }
    let f = GetProcAddress(lib, name.as_ptr() as *const _);
    (!f.is_null()).then(|| std::mem::transmute_copy(&f))
}

unsafe fn device() -> Option<Gpu> {
    type CreateD3d = unsafe extern "system" fn(This, u32, HMODULE, u32, *const u32, u32, u32, *mut This, *mut u32, *mut This) -> HRESULT;
    type CreateComp = unsafe extern "system" fn(This, *const GUID, *mut This) -> HRESULT;
    let create: CreateD3d = export("d3d11.dll", c"D3D11CreateDevice")?;
    let create_comp: CreateComp = export("dcomp.dll", c"DCompositionCreateDevice")?;
    let (mut dev, mut ctx) = (Com::null(), Com::null());
    // a hardware device that takes BGRA pictures
    if create(null_mut(), 1, 0, 0x20, null(), 0, 7, &mut dev.0, null_mut(), &mut ctx.0) < 0 || dev.is_null() || ctx.is_null() {
        return None;
    }
    let dxgi = dev.query(&IID_DXGI_DEVICE)?;
    let mut comp = Com::null();
    if create_comp(dxgi.0, &IID_DCOMP_DEVICE, &mut comp.0) < 0 || comp.is_null() {
        return None;
    }
    Some(Gpu { context: Mutex::new(ctx), comp, boost: export("dcomp.dll", c"DCompositionBoostCompositorClock") })
}

impl Gpu {
    /// Did the graphics driver restart, or the card go away?
    unsafe fn lost(&self) -> bool {
        let state: unsafe extern "system" fn(This, *mut BOOL) -> HRESULT = self.comp.f(26);
        let mut valid = 0;
        state(self.comp.0, &mut valid) < 0 || valid == 0
    }
    unsafe fn commit(&self) -> bool {
        self.comp.f::<unsafe extern "system" fn(This) -> HRESULT>(3)(self.comp.0) >= 0
    }
    /// Until the compositor has taken the last commit.
    unsafe fn taken(&self) {
        self.comp.f::<unsafe extern "system" fn(This) -> HRESULT>(4)(self.comp.0);
    }
    unsafe fn make(&self, slot: usize) -> Option<Com> {
        let mut out = Com::null();
        (self.comp.f::<unsafe extern "system" fn(This, *mut This) -> HRESULT>(slot)(self.comp.0, &mut out.0) >= 0 && !out.is_null()).then_some(out)
    }
    /// The picture, on the graphics card.
    unsafe fn surface(&self, pic: &Pic) -> Option<Com> {
        let create: unsafe extern "system" fn(This, u32, u32, u32, u32, *mut This) -> HRESULT = self.comp.f(8);
        let mut s = Com::null();
        if create(self.comp.0, pic.w as u32, pic.h as u32, 87 /*B8G8R8A8_UNORM*/, 1 /*premultiplied*/, &mut s.0) < 0 || s.is_null() {
            return None;
        }
        let ctx = self.context.lock().unwrap();
        let begin: unsafe extern "system" fn(This, *const RECT, *const GUID, *mut This, *mut POINT) -> HRESULT = s.f(3);
        let (mut tex, mut at) = (Com::null(), POINT { x: 0, y: 0 });
        if begin(s.0, null(), &IID_TEXTURE2D, &mut tex.0, &mut at) < 0 || tex.is_null() {
            return None;
        }
        // left, top, front, right, bottom, back
        let place = [at.x as u32, at.y as u32, 0, (at.x + pic.w) as u32, (at.y + pic.h) as u32, 1];
        let update: unsafe extern "system" fn(This, This, u32, *const u32, *const c_void, u32, u32) = ctx.f(48);
        update(ctx.0, tex.0, 0, place.as_ptr(), pic.bits as *const c_void, pic.w as u32 * 4, 0);
        drop(tex);
        (s.f::<unsafe extern "system" fn(This) -> HRESULT>(4)(s.0) >= 0).then_some(s)
    }
}

/// The picture in a window that spans the panel's place and the way to the taskbar. The
/// window stays still and cuts the picture off at the taskbar; the picture moves in it.
pub struct Slide {
    gpu: Arc<Gpu>,
    pub hwnd: HWND,
    visual: Com,
    _target: Com,
    boosted: bool,
    /// Moves sideways, and the picture's coordinate when it is in place.
    sideways: bool,
    base: f32,
    /// +1: the taskbar is at the end of the axis (bottom, right).
    dir: f32,
}

/// The window, and the picture's place in it: sideways, coordinate, direction.
fn window(p: &Path) -> (RECT, bool, i32, i32) {
    let mut w = p.place;
    match p.edge {
        config::EDGE_TOP => {
            w.top = p.line;
            (w, false, p.place.top - p.line, -1)
        }
        config::EDGE_LEFT => {
            w.left = p.line;
            (w, true, p.place.left - p.line, -1)
        }
        config::EDGE_RIGHT => {
            w.right = p.line;
            (w, true, 0, 1)
        }
        _ => {
            w.bottom = p.line;
            (w, false, 0, 1)
        }
    }
}

impl Slide {
    pub fn new(pic: &Pic, p: &Path) -> Option<Slide> {
        Slide::with(|gpu| unsafe { Slide::make(gpu, pic, p) })
    }
    /// Make one with the device, if it is ready.
    fn with(make: impl FnOnce(Arc<Gpu>) -> Option<Slide>) -> Option<Slide> {
        let gpu = match &*DEVICE.lock().unwrap() {
            Device::Ready(g) => g.clone(),
            _ => return None,
        };
        let made = make(gpu.clone());
        if made.is_none() && unsafe { gpu.lost() } {
            info!("the graphics device was lost: making another");
            *DEVICE.lock().unwrap() = Device::Unasked;
            warm();
        }
        made
    }
    unsafe fn make(gpu: Arc<Gpu>, pic: &Pic, p: &Path) -> Option<Slide> {
        let (w, sideways, base, dir) = window(p);
        Slide::hold(gpu, pic, &w, sideways, base, dir)
    }
    /// The picture in a window at `w`, not shown yet.
    unsafe fn hold(gpu: Arc<Gpu>, pic: &Pic, w: &RECT, sideways: bool, base: i32, dir: i32) -> Option<Slide> {
        let surface = gpu.surface(pic)?;
        let visual = gpu.make(7)?;
        if visual.f::<unsafe extern "system" fn(This, This) -> HRESULT>(15)(visual.0, surface.0) < 0 {
            return None;
        }
        let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
        let hwnd = CreateWindowExW(ex, wz("Static").as_ptr(), wz("").as_ptr(), WS_POPUP, w.left, w.top, gfx::width(w), gfx::height(w), 0, 0, hinst(), null_mut());
        if hwnd == 0 {
            return None;
        }
        SetLayeredWindowAttributes(hwnd, 0, 255, 2 /*LWA_ALPHA*/);
        let mut target = Com::null();
        let get: unsafe extern "system" fn(This, HWND, BOOL, *mut This) -> HRESULT = gpu.comp.f(6);
        if get(gpu.comp.0, hwnd, 1, &mut target.0) < 0 || target.is_null() || target.f::<unsafe extern "system" fn(This, This) -> HRESULT>(3)(target.0, visual.0) < 0 {
            DestroyWindow(hwnd);
            return None;
        }
        // a screen that lowers its refresh rate by itself goes to its highest meanwhile
        let boosted = gpu.boost.is_some_and(|b| b(1) >= 0);
        Some(Slide { gpu, hwnd, visual, _target: target, boosted, sideways, base: base as f32, dir: dir as f32 })
    }
    // (the compiler puts the overload that takes an animation before the one with a number)
    unsafe fn set(&self, sideways: bool, v: f32) {
        self.visual.f::<unsafe extern "system" fn(This, f32) -> HRESULT>(if sideways { 4 } else { 6 })(self.visual.0, v);
    }
    /// Show the picture `off` pixels from its place; back when it is on its way to the screen.
    pub fn show(&self, off: i32) {
        unsafe {
            self.set(!self.sideways, 0.0);
            self.set(self.sideways, self.base + self.dir * off as f32);
            self.gpu.commit();
            ShowWindow(self.hwnd, SW_SHOWNA);
            self.gpu.taken();
        }
    }
    /// Start the way from `from` to `to`, `ms` long. False: it can't.
    pub fn go(&self, from: i32, to: i32, ms: f32) -> bool {
        unsafe {
            let Some(anim) = self.gpu.make(25) else { return false };
            let [c0, c1, c2, c3] = curve(from, to, ms / 1000.0);
            let (d, end) = (self.dir, self.base + self.dir * to as f32);
            let add: unsafe extern "system" fn(This, f64, f32, f32, f32, f32) -> HRESULT = anim.f(5);
            let finish: unsafe extern "system" fn(This, f64, f32) -> HRESULT = anim.f(8);
            let attach: unsafe extern "system" fn(This, This) -> HRESULT = self.visual.f(if self.sideways { 3 } else { 5 });
            self.set(!self.sideways, 0.0);
            let ok = add(anim.0, 0.0, self.base + d * c0, d * c1, d * c2, d * c3) >= 0 && finish(anim.0, ms as f64 / 1000.0, end) >= 0 && attach(self.visual.0, anim.0) >= 0 && self.gpu.commit();
            ShowWindow(self.hwnd, SW_SHOWNA);
            self.gpu.taken();
            ok
        }
    }
}
impl Drop for Slide {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
            if let Some(b) = self.gpu.boost.filter(|_| self.boosted) {
                b(0);
            }
        }
    }
}

/// A picture that goes anywhere on the screens, moved by its owner (floating.rs).
pub struct Carry {
    slide: Slide,
    origin: (i32, i32),
}
impl Carry {
    pub fn new(pic: &Pic, x: i32, y: i32) -> Option<Carry> {
        // (all the screens: a window without a bitmap of its own costs nothing)
        let at = |i: i32| unsafe { GetSystemMetrics(i) };
        let all = gfx::rcw(at(SM_XVIRTUALSCREEN), at(SM_YVIRTUALSCREEN), at(SM_CXVIRTUALSCREEN), at(SM_CYVIRTUALSCREEN));
        let slide = Slide::with(|gpu| unsafe { Slide::hold(gpu, pic, &all, false, 0, 1) })?;
        let c = Carry { slide, origin: (all.left, all.top) };
        c.at(x, y);
        unsafe {
            ShowWindow(c.slide.hwnd, SW_SHOWNA);
            c.slide.gpu.taken();
        }
        Some(c)
    }
    /// Put its top left corner at a point of the screen.
    pub fn at(&self, x: i32, y: i32) {
        unsafe {
            self.slide.set(true, (x - self.origin.0) as f32);
            self.slide.set(false, (y - self.origin.1) as f32);
            self.slide.gpu.commit();
        }
    }
}

/// `super::ease` as the polynomial of the seconds since the start.
fn curve(from: i32, to: i32, secs: f32) -> [f32; 4] {
    let (a, d) = (from as f32, (to - from) as f32);
    if to < from {
        [a, 3.0 * d / secs, -3.0 * d / (secs * secs), d / (secs * secs * secs)]
    } else {
        [a, 0.0, d / (secs * secs), 0.0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn same_curve() {
        for (from, to) in [(700, 0), (0, 700), (300, 0)] {
            let c = curve(from, to, 0.2);
            for i in 0..=10 {
                let t = i as f32 / 10.0;
                let s = t * 0.2;
                let v = c[0] + s * (c[1] + s * (c[2] + s * c[3]));
                assert!((v - super::super::ease(from, to, t)).abs() < 0.1);
            }
        }
    }

    /// The compositor takes the picture and its way, from every edge. (What it shows can't be
    /// read back: it draws no window outside of the screens. Passes over a PC without a GPU.)
    #[test]
    fn moves_on_the_gpu() {
        warm();
        let t0 = Instant::now();
        while matches!(*DEVICE.lock().unwrap(), Device::Coming) && t0.elapsed().as_secs() < 10 {
            std::thread::sleep(Duration::from_millis(5));
        }
        println!("gpu: device after {:?}", t0.elapsed());
        if !matches!(*DEVICE.lock().unwrap(), Device::Ready(_)) {
            return;
        }
        let place = gfx::rcw(-20000, -20000, 200, 300);
        for (edge, line) in [(config::EDGE_BOTTOM, place.bottom + 12), (config::EDGE_TOP, place.top - 12), (config::EDGE_LEFT, place.left - 12), (config::EDGE_RIGHT, place.right + 12)] {
            let p = Path { edge, line, place };
            let far = super::super::travel(edge, line, &place);
            let pic = super::super::picture(200, 300, 0, |dc| gfx::fill(dc, &gfx::rc(0, 0, 200, 300), gfx::rgb(200, 100, 50))).unwrap();
            let s = Slide::new(&pic, &p).expect("a slide");
            assert!(s.go(far, 0, 20.0));
            s.show(far / 2);
            assert!(s.go(far / 2, far, 20.0));
            // the window reaches from the panel's far side to the taskbar, and no further
            let (w, _, _, _) = window(&p);
            assert!(match edge {
                config::EDGE_TOP => w.top == line && w.bottom == place.bottom,
                config::EDGE_LEFT => w.left == line && w.right == place.right,
                config::EDGE_RIGHT => w.right == line && w.left == place.left,
                _ => w.bottom == line && w.top == place.top,
            });
        }
    }
}
