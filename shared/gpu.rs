//! Drawing windows with the graphics card (Direct2D), for apps that draw with GDI. Experimental, off by default.
//!
//! An app keeps drawing as it does, on the DC of a back buffer. When `Surface::begin` answers with a DC, what is
//! drawn on it through the functions here goes to Direct2D, which shows it when `Surface::end` is called. The DC
//! stays the owner of the state: clip, viewport origin, font, colors are read from it for each drawing.
//! * Fills, round shapes and lines are Direct2D's.
//! * Text is drawn once by GDI, so it is the same text at the same place, and kept as a texture (`Text`).
//! * Pictures are textures; the small ones are kept, known by their pixels.
//! * Anything else goes `through` the real DC: drawn by GDI on black and on white, which tells its transparency.
//!
//! Everything belongs to the thread of the window. When something fails the window is drawn by GDI, as without this.
//! Source included: #[path = "../../../shared/gpu.rs"] mod gpu; shared/gui.rs includes it.
#![allow(non_snake_case, dead_code, clippy::too_many_arguments, clippy::missing_safety_doc)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{c_void, CStr};
use std::hash::{Hash, Hasher};
use std::mem::{size_of, ManuallyDrop};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::OnceLock;

type This = *mut c_void;
type Handle = isize;
/// Left, top, right, bottom: a RECT.
pub type Rc = [i32; 4];

// The compiler compares these declarations with the app's own of the same functions: they have to be alike.
#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn WindowFromDC(dc: Handle) -> Handle;
    fn GetWindowLongPtrW(h: Handle, i: i32) -> isize;
    fn InvalidateRect(h: Handle, r: *const Rect, erase: i32) -> i32;
    fn IsWindow(h: Handle) -> i32;
    fn SetTimer(h: Handle, id: usize, ms: u32, f: *const c_void) -> usize;
    fn KillTimer(h: Handle, id: usize) -> i32;
    fn DrawTextW(dc: Handle, s: *const u16, n: i32, r: *mut Rect, f: u32) -> i32;
}
#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    fn CreateCompatibleDC(dc: Handle) -> Handle;
    fn DeleteDC(dc: Handle) -> i32;
    fn SelectObject(dc: Handle, o: Handle) -> Handle;
    fn DeleteObject(o: Handle) -> i32;
    fn GetObjectW(o: Handle, n: i32, p: *mut c_void) -> i32;
    fn GetCurrentObject(dc: Handle, kind: u32) -> Handle;
    fn GetStockObject(i: i32) -> Handle;
    fn GetClipBox(dc: Handle, r: *mut Rc) -> i32;
    fn GetViewportOrgEx(dc: Handle, p: *mut [i32; 2]) -> i32;
    fn GetTextColor(dc: Handle) -> u32;
    fn SetTextColor(dc: Handle, c: u32) -> u32;
    fn GetDCBrushColor(dc: Handle) -> u32;
    fn GetBkMode(dc: Handle) -> i32;
    fn SetBkMode(dc: Handle, m: i32) -> i32;
    fn GetStretchBltMode(dc: Handle) -> i32;
    fn BitBlt(dst: Handle, x: i32, y: i32, w: i32, h: i32, src: Handle, sx: i32, sy: i32, rop: u32) -> i32;
    fn GdiFlush() -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> Handle;
    fn GetProcAddress(m: Handle, name: *const u8) -> *const c_void;
}

const SRCCOPY: u32 = 0x00CC_0020;
const BGRA: u32 = 87;
const PREMULTIPLIED: u32 = 1;
const OPAQUE: u32 = 3;
/// What the kept textures may take.
const KEEP_BYTES: usize = 64 << 20;
/// Larger pictures (in pixels) aren't kept: they are usually different each time (a video, a canvas).
const KEEP_PIXELS: usize = 512 * 512;
const MAX_SIDE: i32 = 16384;

// ---- on or off --------------------------------------------------------------------------------

static WANTED: AtomicBool = AtomicBool::new(false);
static FAILURES: AtomicU32 = AtomicU32::new(0);
static LOG: OnceLock<fn(&str)> = OnceLock::new();

/// At the start of the process: draw its windows with the graphics card. `log` gets what is worth knowing.
pub fn enable(on: bool, log: fn(&str)) {
    let _ = LOG.set(log);
    WANTED.store(on, Ordering::Relaxed);
}
pub fn enabled() -> bool {
    WANTED.load(Ordering::Relaxed)
}
fn say(s: &str) {
    if let Some(f) = LOG.get() {
        f(s);
    }
}

// ---- COM ---------------------------------------------------------------------------------------

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);
const IID_FACTORY1: Guid = Guid(0xbb12d362, 0xdaee, 0x4b9a, [0xaa, 0x1d, 0x14, 0xba, 0x40, 0x1c, 0xfa, 0x1f]);
const IID_DXGI_DEVICE: Guid = Guid(0x54ec77fa, 0x1377, 0x44e6, [0x8c, 0x32, 0x88, 0xfd, 0x5f, 0x44, 0xc8, 0x4c]);
const IID_DXGI_FACTORY2: Guid = Guid(0x50c83a1c, 0xe072, 0x4c48, [0x87, 0xb0, 0x36, 0x30, 0xfa, 0x36, 0xa6, 0xd0]);
const IID_DXGI_SURFACE: Guid = Guid(0xcafcb56c, 0x6ac3, 0x4889, [0xbf, 0x47, 0x9e, 0x23, 0xbb, 0xd2, 0x60, 0xec]);
const IID_TEXTURE2D: Guid = Guid(0x6f15aaf2, 0xd208, 0x4e89, [0x9a, 0xb4, 0x48, 0x95, 0x35, 0xd3, 0x4f, 0x9c]);

struct Com(This);
impl Com {
    fn none() -> Com {
        Com(null_mut())
    }
    /// A method, by its place in the interface's table.
    unsafe fn f<F: Copy>(&self, slot: usize) -> F {
        let table = *(self.0 as *const *const *const c_void);
        std::mem::transmute_copy(&*table.add(slot))
    }
    /// What a call leaves in its last argument.
    unsafe fn made(make: impl FnOnce(*mut This) -> i32) -> Result<Com, i32> {
        let mut c = Com::none();
        let hr = make(&mut c.0);
        if hr < 0 || c.0.is_null() {
            Err(hr)
        } else {
            Ok(c)
        }
    }
    unsafe fn query(&self, iid: &Guid) -> Result<Com, i32> {
        Com::made(|o| self.f::<unsafe extern "system" fn(This, *const Guid, *mut This) -> i32>(0)(self.0, iid, o))
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { self.f::<unsafe extern "system" fn(This) -> u32>(2)(self.0) };
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct P2(f32, f32);
#[repr(C)]
#[derive(Clone, Copy)]
struct SizeU(u32, u32);
#[repr(C)]
struct RoundedRect {
    r: [f32; 4],
    rx: f32,
    ry: f32,
}
#[repr(C)]
struct EllipseF {
    c: P2,
    rx: f32,
    ry: f32,
}
#[repr(C)]
struct BitmapProps {
    format: u32,
    alpha: u32,
    dpi: [f32; 2],
}
#[repr(C)]
struct BitmapProps1 {
    format: u32,
    alpha: u32,
    dpi: [f32; 2],
    options: u32,
    context: This,
}
#[repr(C)]
struct StrokeProps {
    caps: [u32; 3],
    join: u32,
    miter: f32,
    dash: u32,
    offset: f32,
}
#[repr(C)]
struct SwapDesc {
    w: u32,
    h: u32,
    format: u32,
    stereo: i32,
    samples: [u32; 2],
    usage: u32,
    buffers: u32,
    scaling: u32,
    effect: u32,
    alpha: u32,
    flags: u32,
}
#[repr(C)]
struct PresentParams {
    n: u32,
    dirty: *const Rc,
    scroll: *const c_void,
    offset: *const c_void,
}
#[repr(C)]
struct TextureDesc {
    w: u32,
    h: u32,
    mips: u32,
    count: u32,
    format: u32,
    samples: [u32; 2],
    usage: u32,
    bind: u32,
    cpu: u32,
    misc: u32,
}
#[repr(C)]
struct Mapped {
    data: *const u8,
    pitch: u32,
    depth: u32,
}

// ---- state of a thread -------------------------------------------------------------------------

type CreateDib = unsafe extern "system" fn(Handle, *const c_void, u32, *mut *mut c_void, Handle, u32) -> Handle;
/// CreateDIBSection, looked up: the apps declare it each with its own type for the header.
fn dib_section() -> Option<CreateDib> {
    static F: OnceLock<Option<CreateDib>> = OnceLock::new();
    *F.get_or_init(|| unsafe { export("gdi32.dll", c"CreateDIBSection") })
}

/// A bitmap in memory GDI can draw on, with its pixels (top row first).
struct Dib {
    dc: Handle,
    bmp: Handle,
    old: Handle,
    bits: *mut u32,
    w: i32,
    h: i32,
}
impl Dib {
    const fn none() -> Dib {
        Dib { dc: 0, bmp: 0, old: 0, bits: null_mut(), w: 0, h: 0 }
    }
    /// At least this large.
    unsafe fn ensure(&mut self, w: i32, h: i32) -> bool {
        if self.dc != 0 && w <= self.w && h <= self.h {
            return true;
        }
        let (w, h) = (w.max(self.w).max(1), h.max(self.h).max(1));
        self.free();
        // BITMAPINFOHEADER: 32 bits, top row first
        let head: [i32; 10] = [40, w, -h, 1 | 32 << 16, 0, 0, 0, 0, 0, 0];
        self.dc = CreateCompatibleDC(0);
        let mut bits = null_mut();
        self.bmp = dib_section().map_or(0, |create| create(self.dc, head.as_ptr() as *const c_void, 0, &mut bits, 0, 0));
        if self.dc == 0 || self.bmp == 0 || bits.is_null() {
            self.free();
            return false;
        }
        self.old = SelectObject(self.dc, self.bmp);
        (self.bits, self.w, self.h) = (bits as *mut u32, w, h);
        true
    }
    unsafe fn free(&mut self) {
        if self.old != 0 {
            SelectObject(self.dc, self.old);
        }
        if self.bmp != 0 {
            DeleteObject(self.bmp);
        }
        if self.dc != 0 {
            DeleteDC(self.dc);
        }
        *self = Dib::none();
    }
}

/// A texture that is kept.
struct Kept {
    /// None: there is nothing to see in it.
    bmp: Option<Com>,
    /// Where it goes, from the place asked for, and its size.
    at: (i32, i32),
    size: (i32, i32),
    used: u64,
}
impl Kept {
    fn bytes(&self) -> usize {
        self.size.0 as usize * self.size.1 as usize * 4 + 64
    }
}

struct Gpu {
    factory: Com,
    d3d: Com,
    /// ID3D11DeviceContext.
    ctx: Com,
    dxgi: Com,
    /// ID2D1DeviceContext.
    d2d: Com,
    brush: Com,
    solid: Com,
    dashed: Com,
    kept: HashMap<u64, Kept>,
    bytes: usize,
    /// Counts the frames.
    now: u64,
    /// Bitmaps that never change: their handle and texture.
    still: Vec<(Handle, Option<(Com, i32, i32)>)>,
    scratch: Dib,
}

/// The swap chain of a window.
struct Canvas {
    hwnd: Handle,
    target: Com,
    chain: Com,
    w: i32,
    h: i32,
    /// Nothing was shown with this size yet.
    fresh: bool,
}

/// What is being drawn.
struct Frame {
    hwnd: Handle,
    bits: *mut u32,
    stride: i32,
    w: i32,
    h: i32,
    clip: Option<Rc>,
}

struct State {
    gpu: Option<Gpu>,
    canvases: Vec<Canvas>,
    frame: Option<Frame>,
}

thread_local! {
    // Never dropped: releasing a device while a thread ends can wait for the driver's own threads forever. A thread
    // that ends before its process calls `end_thread`.
    static STATE: ManuallyDrop<RefCell<State>> = const { ManuallyDrop::new(RefCell::new(State { gpu: None, canvases: Vec::new(), frame: None })) };
    /// The DC that is drawn with the graphics card at this moment.
    static CURRENT: Cell<Handle> = const { Cell::new(0) };
}

/// Is this DC drawn with the graphics card? Then draw on it with the functions here.
#[inline]
pub fn on(dc: Handle) -> bool {
    dc != 0 && CURRENT.with(|c| c.get()) == dc
}

/// The last thing of a thread with windows, when the process goes on without it.
pub fn end_thread() {
    CURRENT.with(|c| c.set(0));
    STATE.with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() {
            s.frame = None;
            s.canvases.clear();
            s.gpu = None;
        }
    });
}

unsafe fn export<F: Copy>(dll: &str, name: &CStr) -> Option<F> {
    let w: Vec<u16> = dll.encode_utf16().chain([0]).collect();
    let lib = LoadLibraryW(w.as_ptr());
    if lib == 0 {
        return None;
    }
    let f = GetProcAddress(lib, name.as_ptr() as *const u8);
    (!f.is_null()).then(|| std::mem::transmute_copy(&f))
}

impl Gpu {
    /// None: this PC can't. (Without a graphics card Windows does this with the processor.)
    unsafe fn new() -> Result<Gpu, i32> {
        type CreateD3d = unsafe extern "system" fn(This, u32, Handle, u32, *const u32, u32, u32, *mut This, *mut u32, *mut This) -> i32;
        type CreateD2d = unsafe extern "system" fn(u32, *const Guid, *const u32, *mut This) -> i32;
        let create_d3d: CreateD3d = export("d3d11.dll", c"D3D11CreateDevice").ok_or(-1)?;
        let create_d2d: CreateD2d = export("d2d1.dll", c"D2D1CreateFactory").ok_or(-2)?;
        let mut ctx = Com::none();
        // BGRA pictures; 1: hardware, 5: WARP, the processor
        let mut device = |kind: u32| Com::made(|o| create_d3d(null_mut(), kind, 0, 0x20, null(), 0, 7, o, null_mut(), &mut ctx.0));
        let d3d = device(1).or_else(|_| device(5))?;
        let device = d3d.query(&IID_DXGI_DEVICE)?;
        let adapter = Com::made(|o| device.f::<unsafe extern "system" fn(This, *mut This) -> i32>(7)(device.0, o))?;
        let dxgi = Com::made(|o| adapter.f::<unsafe extern "system" fn(This, *const Guid, *mut This) -> i32>(6)(adapter.0, &IID_DXGI_FACTORY2, o))?;
        let factory = Com::made(|o| create_d2d(0, &IID_FACTORY1, null(), o))?;
        let d2 = Com::made(|o| factory.f::<unsafe extern "system" fn(This, This, *mut This) -> i32>(17)(factory.0, device.0, o))?;
        let d2d = Com::made(|o| d2.f::<unsafe extern "system" fn(This, u32, *mut This) -> i32>(4)(d2.0, 0, o))?;
        let brush = Com::made(|o| d2d.f::<unsafe extern "system" fn(This, *const [f32; 4], *const c_void, *mut This) -> i32>(8)(d2d.0, &[0.0, 0.0, 0.0, 1.0], null(), o))?;
        let stroke = |dash: u32| {
            let p = StrokeProps { caps: [0; 3], join: 2, miter: 10.0, dash, offset: 0.0 };
            Com::made(|o| factory.f::<unsafe extern "system" fn(This, *const StrokeProps, *const f32, u32, *mut This) -> i32>(11)(factory.0, &p, null(), 0, o))
        };
        let (solid, dashed) = (stroke(0)?, stroke(1)?);
        // DXGI_ADAPTER_DESC starts with the name
        let mut desc = [0u16; 256];
        if adapter.f::<unsafe extern "system" fn(This, *mut u16) -> i32>(8)(adapter.0, desc.as_mut_ptr()) >= 0 {
            let n = desc[..128].iter().position(|&c| c == 0).unwrap_or(128);
            say(&format!("windows of this thread are drawn with {}", String::from_utf16_lossy(&desc[..n])));
        }
        Ok(Gpu { factory, d3d, ctx, dxgi, d2d, brush, solid, dashed, kept: HashMap::new(), bytes: 0, now: 0, still: vec![], scratch: Dib::none() })
    }

    unsafe fn canvas(&self, hwnd: Handle, w: i32, h: i32) -> Result<Canvas, i32> {
        // One buffer that keeps what it has, copied to the window (not "flip"): it goes along with child windows,
        // window regions and GDI.
        let desc = SwapDesc { w: w as u32, h: h as u32, format: BGRA, stereo: 0, samples: [1, 0], usage: 0x20, buffers: 1, scaling: 0, effect: 1, alpha: 0, flags: 0 };
        type Create = unsafe extern "system" fn(This, This, Handle, *const SwapDesc, *const c_void, This, *mut This) -> i32;
        let chain = Com::made(|o| self.dxgi.f::<Create>(15)(self.dxgi.0, self.d3d.0, hwnd, &desc, null(), null_mut(), o))?;
        // no full screen of its own with Alt+Enter
        self.dxgi.f::<unsafe extern "system" fn(This, Handle, u32) -> i32>(8)(self.dxgi.0, hwnd, 3);
        let target = self.target(&chain)?;
        Ok(Canvas { hwnd, target, chain, w, h, fresh: true })
    }
    unsafe fn target(&self, chain: &Com) -> Result<Com, i32> {
        let surface = Com::made(|o| chain.f::<unsafe extern "system" fn(This, u32, *const Guid, *mut This) -> i32>(9)(chain.0, 0, &IID_DXGI_SURFACE, o))?;
        // a target that isn't drawn anywhere else
        let p = BitmapProps1 { format: BGRA, alpha: OPAQUE, dpi: [96.0; 2], options: 3, context: null_mut() };
        Com::made(|o| self.d2d.f::<unsafe extern "system" fn(This, This, *const BitmapProps1, *mut This) -> i32>(62)(self.d2d.0, surface.0, &p, o))
    }
    unsafe fn set_target(&self, t: This) {
        self.d2d.f::<unsafe extern "system" fn(This, This)>(74)(self.d2d.0, t);
    }

    unsafe fn color(&self, c: u32, alpha: f32) -> This {
        let ch = |s: u32| (c >> s & 255) as f32 / 255.0;
        self.brush.f::<unsafe extern "system" fn(This, *const [f32; 4])>(8)(self.brush.0, &[ch(0), ch(8), ch(16), alpha]);
        self.brush.0
    }
    unsafe fn smooth(&self, on: bool) {
        self.d2d.f::<unsafe extern "system" fn(This, u32)>(32)(self.d2d.0, !on as u32);
    }
    unsafe fn fill(&self, r: &Rc, c: u32, alpha: f32) {
        self.smooth(false);
        self.d2d.f::<unsafe extern "system" fn(This, *const [f32; 4], This)>(17)(self.d2d.0, &r.map(|v| v as f32), self.color(c, alpha));
    }
    unsafe fn texture(&self, w: i32, h: i32, px: *const u32, stride: i32, alpha: u32) -> Option<Com> {
        let p = BitmapProps { format: BGRA, alpha, dpi: [96.0; 2] };
        type Create = unsafe extern "system" fn(This, SizeU, *const c_void, u32, *const BitmapProps, *mut This) -> i32;
        Com::made(|o| self.d2d.f::<Create>(4)(self.d2d.0, SizeU(w as u32, h as u32), px as *const c_void, stride as u32 * 4, &p, o)).ok()
    }
    unsafe fn draw(&self, bmp: &Com, to: &Rc, from: &Rc, opacity: f32, mode: u32) {
        type Draw = unsafe extern "system" fn(This, This, *const [f32; 4], f32, u32, *const [f32; 4], *const c_void);
        self.smooth(false);
        self.d2d.f::<Draw>(85)(self.d2d.0, bmp.0, &to.map(|v| v as f32), opacity, mode, &from.map(|v| v as f32), null());
    }

    fn keep(&mut self, key: u64, k: Kept) {
        self.bytes += k.bytes();
        self.kept.insert(key, k);
        if self.bytes > KEEP_BYTES {
            // the half that wasn't used for longest
            let mut ages: Vec<u64> = self.kept.values().map(|k| k.used).collect();
            ages.sort_unstable();
            let (middle, now) = (ages[ages.len() / 2], self.now);
            self.kept.retain(|_, k| k.used > middle || k.used == now);
            self.bytes = self.kept.values().map(Kept::bytes).sum();
        }
    }
    /// Draw pixels at `to`; small ones stay on the graphics card for the next time.
    unsafe fn pixels(&mut self, to: &Rc, w: i32, h: i32, px: *const u32, stride: i32, alpha: u32, opacity: f32, mode: u32) -> bool {
        let from = [0, 0, w, h];
        if w as usize * h as usize > KEEP_PIXELS {
            let Some(t) = self.texture(w, h, px, stride, alpha) else { return false };
            self.draw(&t, to, &from, opacity, mode);
            return true;
        }
        let mut hash = Fnv::new();
        (w, h, alpha).hash(&mut hash);
        for y in 0..h as usize {
            hash.pixels(std::slice::from_raw_parts(px.add(y * stride as usize), w as usize));
        }
        let key = hash.finish();
        if !self.kept.contains_key(&key) {
            let Some(t) = self.texture(w, h, px, stride, alpha) else { return false };
            self.keep(key, Kept { bmp: Some(t), at: (0, 0), size: (w, h), used: self.now });
        }
        let now = self.now;
        if let Some(k) = self.kept.get_mut(&key) {
            k.used = now;
        }
        if let Some(t) = self.kept.get(&key).and_then(|k| k.bmp.as_ref()) {
            self.draw(t, to, &from, opacity, mode);
        }
        true
    }
}
impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe { self.scratch.free() };
    }
}

/// A quick hash: these are looked up for every drawing.
struct Fnv(u64);
impl Fnv {
    fn new() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
    fn word(&mut self, v: u64) {
        self.0 = (self.0 ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 ^= self.0 >> 29;
    }
    fn pixels(&mut self, px: &[u32]) {
        let mut two = px.chunks_exact(2);
        for p in &mut two {
            self.word(p[0] as u64 | (p[1] as u64) << 32);
        }
        if let [p] = two.remainder() {
            self.word(*p as u64);
        }
    }
}
impl Hasher for Fnv {
    fn write(&mut self, b: &[u8]) {
        for c in b.chunks(8) {
            let mut v = [0; 8];
            v[..c.len()].copy_from_slice(c);
            self.word(u64::from_le_bytes(v));
        }
        self.word(b.len() as u64);
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

// ---- a window's surface ------------------------------------------------------------------------

/// The back buffer of a window drawn with the graphics card.
pub struct Surface {
    dib: Dib,
    hwnd: Handle,
}
impl Default for Surface {
    fn default() -> Surface {
        Surface { dib: Dib::none(), hwnd: 0 }
    }
}
impl Surface {
    /// In WM_PAINT, with the DC of BeginPaint and the size of the client area: the DC to draw on, then call `end`.
    /// None: draw it as always.
    pub fn begin(&mut self, window_dc: Handle, w: i32, h: i32) -> Option<Handle> {
        if !enabled() || w <= 0 || h <= 0 || w > MAX_SIDE || h > MAX_SIDE {
            return None;
        }
        unsafe {
            let hwnd = WindowFromDC(window_dc);
            // (a layered window has a bitmap of its own)
            if hwnd == 0 || GetWindowLongPtrW(hwnd, -20) & 0x80000 != 0 || !self.dib.ensure(w, h) {
                return None;
            }
            if self.hwnd != hwnd {
                self.forget();
                self.hwnd = hwnd;
            }
            let r = STATE.with(|s| {
                // busy: something of ours made Windows send this message
                let mut s = s.try_borrow_mut().ok()?;
                let s = &mut *s;
                if let Some(f) = &s.frame {
                    // Another window is in the middle of its drawing. This same one: that drawing never ended.
                    if f.hwnd != hwnd {
                        return None;
                    }
                    stop(s);
                }
                Some(start(s, hwnd, &self.dib, w, h))
            })?;
            if let Err(hr) = r {
                failed(hwnd, hr);
                return None;
            }
            CURRENT.with(|c| c.set(self.dib.dc));
            Some(self.dib.dc)
        }
    }

    /// Between `begin` and `end`.
    pub fn drawing(&self) -> bool {
        on(self.dib.dc)
    }

    /// Show what was drawn in this part of the window.
    pub fn end(&self, part: &Rc) {
        if !on(self.dib.dc) {
            return;
        }
        CURRENT.with(|c| c.set(0));
        let hwnd = self.hwnd;
        let r = STATE.with(|s| s.try_borrow_mut().map_or(Ok(false), |mut s| unsafe { show(&mut s, hwnd, part) }));
        unsafe {
            match r {
                Ok(false) => {}
                // the rest of the window isn't in the new buffer yet
                Ok(true) => _ = InvalidateRect(hwnd, null(), 0),
                Err(hr) => {
                    failed(hwnd, hr);
                    InvalidateRect(hwnd, null(), 0);
                }
            }
        }
    }

    fn forget(&mut self) {
        let hwnd = std::mem::take(&mut self.hwnd);
        if hwnd == 0 {
            return;
        }
        if on(self.dib.dc) {
            CURRENT.with(|c| c.set(0));
        }
        STATE.with(|s| {
            if let Ok(mut s) = s.try_borrow_mut() {
                if s.frame.as_ref().is_some_and(|f| f.hwnd == hwnd) {
                    unsafe { stop(&mut s) };
                }
                s.canvases.retain(|c| c.hwnd != hwnd);
            }
        });
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        self.forget();
        unsafe { self.dib.free() };
    }
}

unsafe fn start(s: &mut State, hwnd: Handle, dib: &Dib, w: i32, h: i32) -> Result<(), i32> {
    if s.gpu.is_none() {
        s.gpu = Some(Gpu::new()?);
    }
    // windows that are gone without telling
    s.canvases.retain(|c| c.hwnd == hwnd || IsWindow(c.hwnd) != 0);
    let gpu = s.gpu.as_mut().ok_or(-3)?;
    let at = s.canvases.iter().position(|c| c.hwnd == hwnd);
    if let Some(i) = at.filter(|&i| (s.canvases[i].w, s.canvases[i].h) != (w, h)) {
        let c = &mut s.canvases[i];
        // nothing may hold the old buffer
        c.target = Com::none();
        let hr = c.chain.f::<unsafe extern "system" fn(This, u32, u32, u32, u32, u32) -> i32>(13)(c.chain.0, 0, w as u32, h as u32, 0, 0);
        match if hr < 0 { Err(hr) } else { gpu.target(&c.chain) } {
            Ok(t) => (c.target, c.w, c.h, c.fresh) = (t, w, h, true),
            Err(_) => _ = s.canvases.remove(i),
        }
    }
    if !s.canvases.iter().any(|c| c.hwnd == hwnd) {
        s.canvases.push(gpu.canvas(hwnd, w, h)?);
    }
    let c = s.canvases.iter().find(|c| c.hwnd == hwnd).ok_or(-4)?;
    gpu.now += 1;
    gpu.set_target(c.target.0);
    gpu.d2d.f::<unsafe extern "system" fn(This)>(48)(gpu.d2d.0);
    s.frame = Some(Frame { hwnd, bits: dib.bits, stride: dib.w, w, h, clip: None });
    Ok(())
}

/// The end of the drawing, shown or not.
unsafe fn stop(s: &mut State) -> i32 {
    let (Some(f), Some(gpu)) = (s.frame.take(), &s.gpu) else { return 0 };
    if f.clip.is_some() {
        gpu.d2d.f::<unsafe extern "system" fn(This)>(46)(gpu.d2d.0);
    }
    let hr = gpu.d2d.f::<unsafe extern "system" fn(This, *mut u64, *mut u64) -> i32>(49)(gpu.d2d.0, null_mut(), null_mut());
    gpu.set_target(null_mut());
    hr
}

/// True: the window has to be drawn whole.
unsafe fn show(s: &mut State, hwnd: Handle, part: &Rc) -> Result<bool, i32> {
    let hr = stop(s);
    if hr < 0 {
        return Err(hr);
    }
    let Some(c) = s.canvases.iter_mut().find(|c| c.hwnd == hwnd) else { return Ok(false) };
    let r = [part[0].max(0), part[1].max(0), part[2].min(c.w), part[3].min(c.h)];
    if r[0] >= r[2] || r[1] >= r[3] {
        return Ok(false);
    }
    let whole = r == [0, 0, c.w, c.h];
    let p = PresentParams { n: if whole { 0 } else { 1 }, dirty: if whole { null() } else { &r }, scroll: null(), offset: null() };
    let hr = c.chain.f::<unsafe extern "system" fn(This, u32, u32, *const PresentParams) -> i32>(22)(c.chain.0, 0, 0, &p);
    if hr < 0 {
        return Err(hr);
    }
    if hr == 0x087A_0001 {
        // it can't be seen now (the PC is locked): once more in a while
        SetTimer(hwnd, 0x6B75, 1000, again as *const c_void);
    }
    Ok(std::mem::take(&mut c.fresh) && !whole)
}
unsafe extern "system" fn again(hwnd: Handle, _: u32, id: usize, _: u32) {
    KillTimer(hwnd, id);
    InvalidateRect(hwnd, null(), 0);
}

/// The device is made again for the next drawing; after a few times it stays off.
fn failed(hwnd: Handle, hr: i32) {
    CURRENT.with(|c| c.set(0));
    let n = FAILURES.fetch_add(1, Ordering::Relaxed) + 1;
    say(&format!("drawing window {hwnd:#x} with the graphics card failed: 0x{:08X}", hr as u32));
    if n >= 3 && WANTED.swap(false, Ordering::Relaxed) {
        say("windows are drawn without the graphics card until the next start");
    }
    let old = STATE.with(|s| {
        s.try_borrow_mut().ok().map(|mut s| {
            unsafe { stop(&mut s) };
            (std::mem::take(&mut s.canvases), s.gpu.take())
        })
    });
    if let Some((canvases, gpu)) = old {
        // the others of this thread too
        for c in &canvases {
            unsafe { InvalidateRect(c.hwnd, null(), 0) };
        }
        drop(canvases);
        drop(gpu);
    }
}

/// Copy what a window of this thread shows to a DC. False: it isn't drawn with the graphics card.
pub fn copy_window(hwnd: Handle, to: Handle) -> bool {
    STATE.with(|s| {
        let Ok(s) = s.try_borrow() else { return false };
        let (Some(gpu), Some(c)) = (&s.gpu, s.canvases.iter().find(|c| c.hwnd == hwnd)) else { return false };
        unsafe { read_back(gpu, c, to) }.is_ok()
    })
}
unsafe fn read_back(gpu: &Gpu, c: &Canvas, to: Handle) -> Result<(), i32> {
    let buffer = Com::made(|o| c.chain.f::<unsafe extern "system" fn(This, u32, *const Guid, *mut This) -> i32>(9)(c.chain.0, 0, &IID_TEXTURE2D, o))?;
    // a copy the processor can read
    let d = TextureDesc { w: c.w as u32, h: c.h as u32, mips: 1, count: 1, format: BGRA, samples: [1, 0], usage: 3, bind: 0, cpu: 0x20000, misc: 0 };
    let copy = Com::made(|o| gpu.d3d.f::<unsafe extern "system" fn(This, *const TextureDesc, *const c_void, *mut This) -> i32>(5)(gpu.d3d.0, &d, null(), o))?;
    gpu.ctx.f::<unsafe extern "system" fn(This, This, This)>(47)(gpu.ctx.0, copy.0, buffer.0);
    let mut m = Mapped { data: null(), pitch: 0, depth: 0 };
    let hr = gpu.ctx.f::<unsafe extern "system" fn(This, This, u32, u32, u32, *mut Mapped) -> i32>(14)(gpu.ctx.0, copy.0, 0, 1, 0, &mut m);
    if hr < 0 || m.data.is_null() {
        return Err(hr);
    }
    let mut dib = Dib::none();
    let ok = dib.ensure(c.w, c.h);
    if ok {
        for y in 0..c.h as usize {
            std::ptr::copy_nonoverlapping(m.data.add(y * m.pitch as usize) as *const u32, dib.bits.add(y * dib.w as usize), c.w as usize);
        }
    }
    gpu.ctx.f::<unsafe extern "system" fn(This, This, u32)>(15)(gpu.ctx.0, copy.0, 0);
    if ok {
        BitBlt(to, 0, 0, c.w, c.h, dib.dc, 0, 0, SRCCOPY);
        dib.free();
    }
    if ok { Ok(()) } else { Err(-5) }
}

// ---- drawing -----------------------------------------------------------------------------------

/// Where a drawing can go: the clip box in the pixels of the window, the viewport's origin.
struct Room {
    clip: Rc,
    org: [i32; 2],
    /// The clip is a shape, not a rectangle: only GDI knows it.
    shape: bool,
}
unsafe fn room(dc: Handle, f: &Frame) -> Option<Room> {
    let (mut b, mut org) = ([0; 4], [0; 2]);
    let kind = GetClipBox(dc, &mut b);
    GetViewportOrgEx(dc, &mut org);
    let clip = [(b[0] + org[0]).max(0), (b[1] + org[1]).max(0), (b[2] + org[0]).min(f.w), (b[3] + org[1]).min(f.h)];
    // 1: empty
    (kind > 1 && clip[0] < clip[2] && clip[1] < clip[3]).then_some(Room { clip, org, shape: kind == 3 })
}
fn moved(r: &Rc, org: &[i32; 2]) -> Rc {
    [r[0] + org[0], r[1] + org[1], r[2] + org[0], r[3] + org[1]]
}
fn both(a: &Rc, b: &Rc) -> Option<Rc> {
    let r = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    (r[0] < r[2] && r[1] < r[3]).then_some(r)
}
unsafe fn set_clip(gpu: &Gpu, f: &mut Frame, clip: Rc) {
    if f.clip == Some(clip) {
        return;
    }
    if f.clip.is_some() {
        gpu.d2d.f::<unsafe extern "system" fn(This)>(46)(gpu.d2d.0);
    }
    gpu.d2d.f::<unsafe extern "system" fn(This, *const [f32; 4], u32)>(45)(gpu.d2d.0, &clip.map(|v| v as f32), 1);
    f.clip = Some(clip);
}
/// Draw something within `r`. True when it is done, also when nothing of it can be seen; false: only GDI can.
unsafe fn op(dc: Handle, r: &Rc, draw: impl FnOnce(&mut Gpu, Rc, Rc) -> bool) -> bool {
    STATE.with(|s| {
        let Ok(mut s) = s.try_borrow_mut() else { return false };
        let State { gpu: Some(gpu), frame: Some(f), .. } = &mut *s else { return false };
        let Some(room) = room(dc, f) else { return true };
        let to = moved(r, &room.org);
        let Some(seen) = both(&to, &room.clip) else { return true };
        if room.shape {
            return false;
        }
        set_clip(gpu, f, room.clip);
        draw(gpu, to, seen)
    })
}

/// Let GDI draw something within `r` on the DC, and take it over. `draw` is called twice.
pub fn through(dc: Handle, r: &Rc, draw: &mut dyn FnMut()) {
    unsafe {
        let Some((area, bits, stride)) = STATE.with(|s| {
            let s = s.try_borrow().ok()?;
            let f = s.frame.as_ref()?;
            let room = room(dc, f)?;
            Some((both(&moved(r, &room.org), &room.clip)?, f.bits, f.stride))
        }) else {
            return;
        };
        let (w, h) = ((area[2] - area[0]) as usize, (area[3] - area[1]) as usize);
        let row = |y: usize| bits.add((area[1] as usize + y) * stride as usize + area[0] as usize);
        let mut on = |back: u32| {
            GdiFlush();
            (0..h).for_each(|y| std::slice::from_raw_parts_mut(row(y), w).fill(back));
            draw();
            GdiFlush();
            (0..h).flat_map(|y| std::slice::from_raw_parts(row(y), w).iter().copied()).collect::<Vec<u32>>()
        };
        let (mut black, white) = (on(0), on(0x00FF_FFFF));
        for (b, w) in black.iter_mut().zip(&white) {
            // what the background shows through is what is missing to be opaque
            let ch = |v: u32, s: u32| v >> s & 255;
            let through = [0, 8, 16].map(|s| ch(*w, s).saturating_sub(ch(*b, s))).into_iter().max().unwrap_or(0);
            *b = *b & 0x00FF_FFFF | (255 - through) << 24;
        }
        STATE.with(|s| {
            let Ok(mut s) = s.try_borrow_mut() else { return };
            let State { gpu: Some(gpu), frame: Some(f), .. } = &mut *s else { return };
            set_clip(gpu, f, area);
            gpu.pixels(&area, w as i32, h as i32, black.as_ptr(), w as i32, PREMULTIPLIED, 1.0, 0);
        });
    }
}

/// FillRect. False: the brush isn't a plain color.
pub fn fill_rect(dc: Handle, r: &Rc, brush: Handle) -> bool {
    unsafe {
        let c = if brush == GetStockObject(18 /*DC_BRUSH*/) {
            GetDCBrushColor(dc)
        } else {
            // LOGBRUSH: style, color, hatch
            let mut b = [0u32; 4];
            if GetObjectW(brush, size_of::<[u32; 4]>() as i32, b.as_mut_ptr() as *mut c_void) == 0 || b[0] != 0 {
                return false;
            }
            b[1]
        };
        fill(dc, r, c, 255)
    }
}
pub fn fill(dc: Handle, r: &Rc, c: u32, alpha: u8) -> bool {
    unsafe {
        op(dc, r, |g, to, _| {
            g.fill(&to, c, alpha as f32 / 255.0);
            true
        })
    }
}

/// A rectangle with round corners, filled (`line` = 0) or its outline, `line` wide, inside of it.
pub fn round(dc: Handle, r: &Rc, radius: f32, line: f32, c: u32) -> bool {
    unsafe {
        op(dc, r, |g, to, _| {
            let half = line / 2.0;
            let [x, y, x2, y2] = to.map(|v| v as f32);
            let radius = radius.min((x2 - x) / 2.0).min((y2 - y) / 2.0) - half;
            let rr = RoundedRect { r: [x + half, y + half, x2 - half, y2 - half], rx: radius.max(0.0), ry: radius.max(0.0) };
            g.smooth(true);
            let brush = g.color(c, 1.0);
            if line > 0.0 {
                g.d2d.f::<unsafe extern "system" fn(This, *const RoundedRect, This, f32, This)>(18)(g.d2d.0, &rr, brush, line, null_mut());
            } else {
                g.d2d.f::<unsafe extern "system" fn(This, *const RoundedRect, This)>(19)(g.d2d.0, &rr, brush);
            }
            true
        })
    }
}
/// The same for the ellipse in a rectangle.
pub fn ellipse(dc: Handle, r: &Rc, line: f32, c: u32) -> bool {
    unsafe {
        op(dc, r, |g, to, _| {
            let [x, y, x2, y2] = to.map(|v| v as f32);
            let e = EllipseF { c: P2((x + x2) / 2.0, (y + y2) / 2.0), rx: ((x2 - x - line) / 2.0).max(0.0), ry: ((y2 - y - line) / 2.0).max(0.0) };
            g.smooth(true);
            let brush = g.color(c, 1.0);
            if line > 0.0 {
                g.d2d.f::<unsafe extern "system" fn(This, *const EllipseF, This, f32, This)>(20)(g.d2d.0, &e, brush, line, null_mut());
            } else {
                g.d2d.f::<unsafe extern "system" fn(This, *const EllipseF, This)>(21)(g.d2d.0, &e, brush);
            }
            true
        })
    }
}

/// Lines from point to point, `width` wide; or the shape inside of them (`width` = 0).
pub fn lines(dc: Handle, points: &[(f32, f32)], width: f32, dashed: bool, c: u32, alpha: u8) -> bool {
    if points.len() < 2 {
        return true;
    }
    let edge = width.ceil() as i32 + 1;
    let mut r = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
    for p in points {
        r = [r[0].min(p.0 as i32 - edge), r[1].min(p.1 as i32 - edge), r[2].max(p.0 as i32 + edge), r[3].max(p.1 as i32 + edge)];
    }
    unsafe {
        op(dc, &r, |g, to, _| {
            let (dx, dy) = ((to[0] - r[0]) as f32, (to[1] - r[1]) as f32);
            let pts: Vec<P2> = points.iter().map(|p| P2(p.0 + dx, p.1 + dy)).collect();
            let Ok(path) = Com::made(|o| g.factory.f::<unsafe extern "system" fn(This, *mut This) -> i32>(10)(g.factory.0, o)) else { return false };
            let Ok(sink) = Com::made(|o| path.f::<unsafe extern "system" fn(This, *mut This) -> i32>(17)(path.0, o)) else { return false };
            let shape = width <= 0.0;
            sink.f::<unsafe extern "system" fn(This, P2, u32)>(5)(sink.0, pts[0], !shape as u32);
            sink.f::<unsafe extern "system" fn(This, *const P2, u32)>(6)(sink.0, pts[1..].as_ptr(), pts.len() as u32 - 1);
            sink.f::<unsafe extern "system" fn(This, u32)>(8)(sink.0, shape as u32);
            if sink.f::<unsafe extern "system" fn(This) -> i32>(9)(sink.0) < 0 {
                return false;
            }
            g.smooth(true);
            let brush = g.color(c, alpha as f32 / 255.0);
            if shape {
                g.d2d.f::<unsafe extern "system" fn(This, This, This, This)>(23)(g.d2d.0, path.0, brush, null_mut());
            } else {
                let style = if dashed { g.dashed.0 } else { g.solid.0 };
                g.d2d.f::<unsafe extern "system" fn(This, This, This, f32, This)>(22)(g.d2d.0, path.0, brush, width, style);
            }
            true
        })
    }
}

/// DrawTextW with the DC's font and color. False: with a background, or huge.
pub fn text(dc: Handle, s: &[u16], r: &Rc, flags: u32) -> bool {
    if s.is_empty() {
        return true;
    }
    unsafe {
        let font = GetCurrentObject(dc, 6 /*OBJ_FONT*/);
        // LOGFONTW: a handle can be another font by the next time
        let mut lf = [0u8; 92];
        if GetBkMode(dc) != 1 || GetObjectW(font, lf.len() as i32, lf.as_mut_ptr() as *mut c_void) == 0 {
            return false;
        }
        let height = i32::from_le_bytes([lf[0], lf[1], lf[2], lf[3]]).abs().max(8);
        // letters lean out of their rectangle
        let pad = height / 2 + 2;
        let (w, h) = (r[2] - r[0], r[3] - r[1]);
        const NOCLIP: u32 = 0x100;
        if w <= 0 || h <= 0 {
            if flags & NOCLIP == 0 {
                return true;
            }
            return false;
        }
        if (w + pad * 2) as i64 * (h + pad * 2) as i64 > 12_000_000 {
            return false;
        }
        let color = GetTextColor(dc) & 0x00FF_FFFF;
        op(dc, &[r[0] - pad, r[1] - pad, r[2] + pad, r[3] + pad], |g, to, _| {
            let mut key = Fnv::new();
            (lf, color, flags, w, h, s).hash(&mut key);
            let key = key.finish();
            if !g.kept.contains_key(&key) {
                let Some(k) = g.write(s, font, color, flags, (w, h), pad) else { return false };
                g.keep(key, k);
            }
            let now = g.now;
            if let Some(k) = g.kept.get_mut(&key) {
                k.used = now;
            }
            let Some(k) = g.kept.get(&key) else { return true };
            if let Some(t) = &k.bmp {
                let (x, y) = (to[0] + k.at.0, to[1] + k.at.1);
                g.draw(t, &[x, y, x + k.size.0, y + k.size.1], &[0, 0, k.size.0, k.size.1], 1.0, 0);
            }
            true
        })
    }
}
impl Gpu {
    /// Text as a texture, cut to what is written.
    unsafe fn write(&mut self, s: &[u16], font: Handle, color: u32, flags: u32, size: (i32, i32), pad: i32) -> Option<Kept> {
        let (w, h) = (size.0 + pad * 2, size.1 + pad * 2);
        if !self.scratch.ensure(w, h) {
            return None;
        }
        let ch = |s: u32| color >> s & 255;
        // dark letters are drawn thinner on white than bright ones on black: each one as it will look
        let bright = ch(0) * 299 + ch(8) * 587 + ch(16) * 114 > 127_000;
        let (d, stride) = (&self.scratch, self.scratch.w as usize);
        GdiFlush();
        for y in 0..h as usize {
            std::slice::from_raw_parts_mut(d.bits.add(y * stride), w as usize).fill(if bright { 0 } else { 0x00FF_FFFF });
        }
        let old = SelectObject(d.dc, font);
        SetBkMode(d.dc, 1);
        SetTextColor(d.dc, if bright { 0x00FF_FFFF } else { 0 });
        let mut r = Rect { left: pad, top: pad, right: pad + size.0, bottom: pad + size.1 };
        // (DT_MODIFYSTRING would write in it)
        DrawTextW(d.dc, s.as_ptr(), s.len() as i32, &mut r, flags & !0x10000);
        SelectObject(d.dc, old);
        GdiFlush();
        // the colored edges of ClearType need the background: here they are gray
        let (mut x0, mut y0, mut x1, mut y1) = (w as usize, h as usize, 0, 0);
        for y in 0..h as usize {
            for (x, p) in std::slice::from_raw_parts_mut(d.bits.add(y * stride), w as usize).iter_mut().enumerate() {
                let sum = (*p & 255) + (*p >> 8 & 255) + (*p >> 16 & 255);
                let a = (if bright { sum } else { 765 - sum } + 1) / 3;
                *p = if a == 0 { 0 } else { a << 24 | (ch(0) * a + 127) / 255 << 16 | (ch(8) * a + 127) / 255 << 8 | (ch(16) * a + 127) / 255 };
                if a != 0 {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
                }
            }
        }
        if x0 >= x1 {
            return Some(Kept { bmp: None, at: (0, 0), size: (0, 0), used: self.now });
        }
        let size = ((x1 - x0) as i32, (y1 - y0) as i32);
        let bmp = self.texture(size.0, size.1, d.bits.add(y0 * stride + x0), stride as i32, PREMULTIPLIED)?;
        Some(Kept { bmp: Some(bmp), at: (x0 as i32, y0 as i32), size, used: self.now })
    }
    /// How to enlarge or reduce: as the DC says, in Direct2D's way.
    unsafe fn mode(dc: Handle, w: i32, h: i32, to: &Rc) -> u32 {
        let (tw, th) = (to[2] - to[0], to[3] - to[1]);
        match GetStretchBltMode(dc) {
            _ if (tw, th) == (w, h) => 0,
            // HALFTONE
            4 if tw < w || th < h => 5,
            4 => 1,
            _ => 0,
        }
    }
}

/// Pixels (premultiplied, or `opaque`: without transparency) in a rectangle.
pub fn picture(dc: Handle, r: &Rc, w: i32, h: i32, px: &[u32], opaque: bool) -> bool {
    if w <= 0 || h <= 0 || w > MAX_SIDE || h > MAX_SIDE || px.len() < w as usize * h as usize {
        return false;
    }
    unsafe {
        op(dc, r, |g, to, _| {
            let mode = Gpu::mode(dc, w, h, &to);
            g.pixels(&to, w, h, px.as_ptr(), w, if opaque { OPAQUE } else { PREMULTIPLIED }, 1.0, mode)
        })
    }
}
/// The same from bytes (blue, green, red, alpha).
pub fn picture_bytes(dc: Handle, r: &Rc, w: i32, h: i32, px: &[u8], opaque: bool) -> bool {
    // the bytes are nearly always where whole numbers could be
    let (before, whole, _) = unsafe { px.align_to::<u32>() };
    if before.is_empty() {
        return picture(dc, r, w, h, whole, opaque);
    }
    let copy: Vec<u32> = px.chunks_exact(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]])).collect();
    picture(dc, r, w, h, &copy, opaque)
}
/// StretchDIBits of a whole picture of 32 bits with its top row first. False: of another kind.
/// `head`: its BITMAPINFOHEADER.
pub unsafe fn stretch_dib(dc: Handle, r: &Rc, from: &Rc, bits: *const c_void, head: *const c_void, rop: u32) -> bool {
    let [_, w, h, depth, compression] = *(head as *const [i32; 5]);
    let h = -h;
    if h <= 0 || w <= 0 || depth >> 16 != 32 || compression != 0 || rop != SRCCOPY || bits.is_null() || bits as usize % 4 != 0 || *from != [0, 0, w, h] {
        return false;
    }
    picture(dc, r, w, h, std::slice::from_raw_parts(bits as *const u32, w as usize * h as usize), true)
}

/// This bitmap won't change until `not_still`: it goes to the graphics card once.
pub fn still(bitmap: Handle) {
    STATE.with(|s| {
        if let Some(g) = s.try_borrow_mut().ok().as_mut().and_then(|s| s.gpu.as_mut()) {
            if bitmap != 0 && !g.still.iter().any(|x| x.0 == bitmap) {
                g.still.push((bitmap, None));
            }
        }
    });
}
pub fn not_still(bitmap: Handle) {
    STATE.with(|s| {
        if let Some(g) = s.try_borrow_mut().ok().as_mut().and_then(|s| s.gpu.as_mut()) {
            g.still.retain(|x| x.0 != bitmap);
        }
    });
}

/// BitBlt, StretchBlt and AlphaBlend from a DC in memory. `alpha`: None = copied; the opacity, and whether its
/// pixels have a transparency of their own (premultiplied).
pub fn blit(dc: Handle, r: &Rc, src: Handle, from: &Rc, alpha: Option<(u8, bool)>) -> bool {
    let (opacity, own) = alpha.unwrap_or((255, false));
    let kind = if own { PREMULTIPLIED } else { OPAQUE };
    unsafe {
        op(dc, r, |g, to, seen| {
            let bitmap = GetCurrentObject(src, 7 /*OBJ_BITMAP*/);
            // BITMAP: type, width, height...
            let mut b = [0i32; 8];
            if GetObjectW(bitmap, size_of::<[i32; 8]>() as i32, b.as_mut_ptr() as *mut c_void) == 0 {
                return false;
            }
            let (mut to, mut from) = (to, *from);
            if (to[2] - to[0], to[3] - to[1]) == (from[2] - from[0], from[3] - from[1]) {
                // only what is seen, and what the bitmap has
                let (dx, dy) = (from[0] - to[0], from[1] - to[1]);
                let Some(r) = both(&seen, &[-dx, -dy, b[1] - dx, b[2].abs() - dy]) else { return true };
                (to, from) = (r, moved(&r, &[dx, dy]));
            } else if from[0] < 0 || from[1] < 0 || from[2] > b[1] || from[3] > b[2].abs() {
                return false;
            }
            let (w, h) = (from[2] - from[0], from[3] - from[1]);
            if w <= 0 || h <= 0 {
                return true;
            }
            let mode = Gpu::mode(dc, w, h, &to);
            let still = g.still.iter().position(|x| x.0 == bitmap);
            // all of a still one, once
            let (bw, bh) = (b[1], b[2].abs());
            let part = if still.is_some() { [0, 0, bw, bh] } else { from };
            if still.is_none_or(|i| g.still[i].1.is_none()) {
                let (w, h) = (part[2] - part[0], part[3] - part[1]);
                if w > MAX_SIDE || h > MAX_SIDE {
                    return false;
                }
                // through a copy: which row comes first in the other one can't be known
                let mut one = Dib::none();
                let big = still.is_some();
                let d = if big { &mut one } else { &mut g.scratch };
                if !d.ensure(w, h) || BitBlt(d.dc, 0, 0, w, h, src, part[0], part[1], SRCCOPY) == 0 {
                    one.free();
                    return false;
                }
                GdiFlush();
                let (bits, stride) = (d.bits, d.w);
                let Some(i) = still else {
                    return g.pixels(&to, w, h, bits, stride, kind, opacity as f32 / 255.0, mode);
                };
                let t = g.texture(w, h, bits, stride, kind);
                one.free();
                let Some(t) = t else { return false };
                g.still[i].1 = Some((t, w, h));
            }
            if let Some((t, _, _)) = still.and_then(|i| g.still[i].1.as_ref()) {
                g.draw(t, &to, &from, opacity as f32 / 255.0, mode);
            }
            true
        })
    }
}
