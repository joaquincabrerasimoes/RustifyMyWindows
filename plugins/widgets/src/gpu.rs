//! The GPU meter: how busy the graphics card is, its memory, temperature, clock and power.
//!
//! As in Rusty Task Manager: DXGI says which cards there are, Windows' counters how busy each one is and how much of its
//! memory is used, and the driver (D3DKMT) the rest. DLLs are loaded when the first meter is shown: a Windows may lack
//! them. All of it runs on a thread of its own, as the counters take a while to start.
use crate::meter::dial;
use crate::panel::{Canvas, Font, Opt};
use crate::reg::wz;
use crate::store::Widget;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::mpsc::{channel, Sender};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    /// As Windows calls it, with a number if there are several of the same.
    pub name: String,
    /// 0 to 1: the part of it that is the busiest.
    pub busy: f32,
    /// In bytes: used and all of it.
    pub memory: (u64, u64),
    /// Celsius.
    pub heat: Option<f32>,
    /// MHz.
    pub clock: Option<f32>,
    /// Per cent of what it may use.
    pub power: Option<f32>,
}

/// The card a widget shows: the one chosen in it, else the one with the most memory.
fn chosen<'a>(w: &Widget, cards: &'a [Card]) -> Option<&'a Card> {
    cards.iter().find(|c| c.name == w.card).or_else(|| cards.iter().rev().max_by_key(|c| c.memory.1))
}
/// `cards`: None until they are known.
pub fn draw(w: &Widget, cards: Option<&[Card]>) -> Canvas {
    let mut c = Canvas::new(236.0, 184.0).scale(w.size);
    let small = |color: &'static str| Font { size: 11.0, weight: 400, align: "center", color };
    let card = cards.and_then(|l| chosen(w, l)).cloned();
    if card.is_none() && cards.is_some() {
        c.glyph([12.0, 44.0, 212.0, 40.0], "E950", 32.0, "dim");
        c.words([20.0, 92.0, 196.0, 48.0], tr!("No graphics card was found"), Font { size: 13.0, ..small("dim") });
        return c;
    }
    let card = card.unwrap_or_default();
    let (used, all) = card.memory;
    dial(&mut c, (72.0, 70.0), 54.0, card.busy, tr!("GPU"));
    dial(&mut c, (180.0, 82.0), 40.0, used as f32 / all.max(1) as f32, tr!("Memory"));
    let gb = |b: u64| b as f64 / (1u64 << 30) as f64;
    c.text([128.0, 128.0, 104.0, 16.0], &format!("{:.1} / {:.0} GB", gb(used), gb(all)), small("dim"));
    let mut more = vec![];
    more.extend(card.heat.map(|t| format!("{t:.0} \u{00b0}C")));
    more.extend(card.clock.map(|m| format!("{m:.0} MHz")));
    more.extend(card.power.map(|p| tf!("Power {0}%", format!("{p:.0}"))));
    c.text([8.0, 146.0, 220.0, 16.0], &more.join("  \u{00b7}  "), small("text"));
    c.text([8.0, 162.0, 220.0, 16.0], &card.name, small("dim"));
    c
}
pub fn menu(w: &Widget, cards: Option<&[Card]>) -> Vec<Opt> {
    let cards = cards.unwrap_or(&[]);
    if cards.len() < 2 {
        return vec![];
    }
    let now = chosen(w, cards).map(|c| c.name.clone());
    vec![Opt::sub(tr!("Graphics card"), cards.iter().map(|c| Opt::new(&format!("card:{}", c.name), &c.name).on(now.as_ref() == Some(&c.name))).collect())]
}

/// Each message asks for one reading, which goes to `out`.
pub fn start(out: impl Fn(Vec<Card>) + Send + 'static) -> Sender<()> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut reader = Reader::new();
        while rx.recv().is_ok() {
            // (only the last one, if there are several)
            while rx.try_recv().is_ok() {}
            out(reader.read());
        }
    });
    tx
}

// ---- Windows

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn LoadLibraryExW(name: *const u16, file: isize, flags: u32) -> isize;
    fn GetProcAddress(lib: isize, name: *const u8) -> *const c_void;
    fn GetSystemPowerStatus(s: *mut [u8; 12]) -> i32;
}
const SYSTEM32: u32 = 0x800;

/// A function of a DLL of Windows. `name` ends in \0.
fn function(lib: isize, name: &str) -> Option<*const c_void> {
    debug_assert!(name.ends_with('\0'));
    let p = if lib == 0 { std::ptr::null() } else { unsafe { GetProcAddress(lib, name.as_ptr()) } };
    (!p.is_null()).then_some(p)
}
fn has_battery() -> bool {
    let mut s = [0; 12];
    // (128: none; 255: not known)
    unsafe { GetSystemPowerStatus(&mut s) != 0 && s[1] & 128 == 0 }
}
fn library(name: &str) -> isize {
    unsafe { LoadLibraryExW(wz(name).as_ptr(), 0, SYSTEM32) }
}
fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}
fn u64_at(b: &[u8], at: usize) -> u64 {
    u32_at(b, at) as u64 | (u32_at(b, at + 4) as u64) << 32
}

/// A card as DXGI describes it.
struct Adapter {
    luid: u64,
    name: String,
    own: u64,
    shared: u64,
    driver: Option<Driver>,
}

fn adapters(gdi: isize) -> Vec<Adapter> {
    type Create = unsafe extern "system" fn(*const [u8; 16], *mut *mut c_void) -> i32;
    type Enum = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
    type Describe = unsafe extern "system" fn(*mut c_void, *mut u8) -> i32;
    type Release = unsafe extern "system" fn(*mut c_void) -> u32;
    // IDXGIFactory1, {770aae78-f26f-4dba-a829-253c83d1b387}
    const FACTORY: [u8; 16] = [0x78, 0xae, 0x0a, 0x77, 0x6f, 0xf2, 0xba, 0x4d, 0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87];
    let mut out: Vec<Adapter> = vec![];
    let Some(create) = function(library("dxgi.dll"), "CreateDXGIFactory1\0") else { return out };
    unsafe {
        let create: Create = std::mem::transmute(create);
        let method = |o: *mut c_void, n: usize| *(*(o as *const *const usize)).add(n);
        let mut factory = std::ptr::null_mut();
        if create(&FACTORY, &mut factory) < 0 || factory.is_null() {
            return out;
        }
        let next: Enum = std::mem::transmute(method(factory, 12));
        for i in 0..32 {
            let mut a = std::ptr::null_mut();
            if next(factory, i, &mut a) < 0 || a.is_null() {
                break;
            }
            // DXGI_ADAPTER_DESC1
            let mut d = [0u8; 320];
            let describe: Describe = std::mem::transmute(method(a, 10));
            let known = describe(a, d.as_mut_ptr()) >= 0;
            let release: Release = std::mem::transmute(method(a, 2));
            release(a);
            let luid = u64_at(&d, 296);
            // not the one of Windows that draws with the processor
            let software = u32_at(&d, 304) & 2 != 0;
            if !known || software || out.iter().any(|x| x.luid == luid) {
                continue;
            }
            let driver = Driver::open(gdi, luid);
            // virtual screens (Parsec, remote desktop) have the name of the card they draw with, but can't draw
            if driver.as_ref().is_some_and(|d| d.kind & 1 == 0) {
                continue;
            }
            let name: Vec<u16> = d[..256].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let name = crate::reg::from_wide(&name).trim().to_string();
            let same = out.iter().filter(|x| x.name == name || x.name.starts_with(&format!("{name} ("))).count();
            out.push(Adapter { luid, name: if same == 0 { name } else { format!("{name} ({})", same + 1) }, own: u64_at(&d, 272), shared: u64_at(&d, 288), driver });
        }
        let release: Release = std::mem::transmute(method(factory, 2));
        release(factory);
    }
    out
}

/// What the driver of a card says, through D3DKMT.
struct Driver {
    adapter: u32,
    query: unsafe extern "system" fn(*const Query) -> i32,
    close: unsafe extern "system" fn(*const u32) -> i32,
    /// D3DKMT_ADAPTERTYPE.
    kind: u32,
}
#[repr(C)]
struct Query {
    adapter: u32,
    what: u32,
    data: *mut c_void,
    size: u32,
}
const ADAPTER_TYPE: u32 = 15;
const NODE_PERFDATA: u32 = 61;
const ADAPTER_PERFDATA: u32 = 62;
/// In `kind`: the stronger one of two cards. In a laptop it sleeps while nothing uses it.
const SLEEPS: u32 = 1 << 4;
impl Driver {
    fn open(gdi: isize, luid: u64) -> Option<Driver> {
        let open = function(gdi, "D3DKMTOpenAdapterFromLuid\0")?;
        let (query, close) = (function(gdi, "D3DKMTQueryAdapterInfo\0")?, function(gdi, "D3DKMTCloseAdapter\0")?);
        let mut o = [luid as u32, (luid >> 32) as u32, 0];
        let mut d = unsafe {
            let open: unsafe extern "system" fn(*mut [u32; 3]) -> i32 = std::mem::transmute(open);
            if open(&mut o) < 0 || o[2] == 0 {
                return None;
            }
            Driver { adapter: o[2], query: std::mem::transmute(query), close: std::mem::transmute(close), kind: 1 }
        };
        if let Some(b) = d.ask::<4>(ADAPTER_TYPE, 0) {
            d.kind = u32_at(&b, 0);
        }
        Some(d)
    }
    /// The first number of some questions is which part they are about.
    fn ask<const N: usize>(&self, what: u32, part: u32) -> Option<[u8; N]> {
        // (it is an array of structs with 64-bit numbers for the driver)
        #[repr(C, align(8))]
        struct Aligned<const N: usize>([u8; N]);
        let mut b = Aligned([0u8; N]);
        b.0[..4].copy_from_slice(&part.to_le_bytes());
        let q = Query { adapter: self.adapter, what, data: b.0.as_mut_ptr() as *mut c_void, size: N as u32 };
        (unsafe { (self.query)(&q) } >= 0).then_some(b.0)
    }
    fn fill(&self, c: &mut Card) {
        if let Some(b) = self.ask::<64>(ADAPTER_PERFDATA, 0) {
            // tenths
            let (power, heat) = (u32_at(&b, 52), u32_at(&b, 56));
            c.power = (1..=2000).contains(&power).then_some(power as f32 / 10.0);
            c.heat = (1..2000).contains(&heat).then_some(heat as f32 / 10.0);
        }
        // of the first engine that has one: the first of all is the one that draws
        c.clock = (0..4).filter_map(|n| self.ask::<56>(NODE_PERFDATA, n)).map(|b| u64_at(&b, 8)).find(|hz| *hz > 1_000_000).map(|hz| hz as f32 / 1e6);
    }
}
impl Drop for Driver {
    fn drop(&mut self) {
        unsafe { (self.close)(&self.adapter) };
    }
}

/// Windows' performance counters (pdh.dll).
struct Counters {
    query: isize,
    collect: unsafe extern "system" fn(isize) -> u32,
    array: unsafe extern "system" fn(isize, u32, *mut u32, *mut u32, *mut u64) -> u32,
    /// By card and engine; by card.
    busy: isize,
    own: isize,
    shared: isize,
    buffer: Vec<u64>,
}
#[repr(C)]
struct Value {
    name: *const u16,
    status: u32,
    value: f64,
}
impl Counters {
    fn new() -> Option<Counters> {
        let pdh = library("pdh.dll");
        let (open, add) = (function(pdh, "PdhOpenQueryW\0")?, function(pdh, "PdhAddEnglishCounterW\0")?);
        let (collect, array) = (function(pdh, "PdhCollectQueryData\0")?, function(pdh, "PdhGetFormattedCounterArrayW\0")?);
        unsafe {
            let open: unsafe extern "system" fn(*const u16, usize, *mut isize) -> u32 = std::mem::transmute(open);
            let add: unsafe extern "system" fn(isize, *const u16, usize, *mut isize) -> u32 = std::mem::transmute(add);
            let mut query = 0;
            if open(std::ptr::null(), 0, &mut query) != 0 {
                return None;
            }
            // (0: this Windows doesn't have it)
            let one = |path: &str| {
                let mut c = 0;
                if add(query, wz(path).as_ptr(), 0, &mut c) == 0 { c } else { 0 }
            };
            let (busy, own, shared) = (one(r"\GPU Engine(*)\Utilization Percentage"), one(r"\GPU Adapter Memory(*)\Dedicated Usage"), one(r"\GPU Adapter Memory(*)\Shared Usage"));
            let c = Counters { query, collect: std::mem::transmute(collect), array: std::mem::transmute(array), busy, own, shared, buffer: vec![0; 8192] };
            // (how busy it is comes from two readings: the first one only starts it)
            (c.collect)(query);
            Some(c)
        }
    }
    fn each(&mut self, counter: isize, mut f: impl FnMut(&str, f64)) {
        const DOUBLE: u32 = 0x200;
        const OVER_100: u32 = 0x8000;
        const MORE_DATA: u32 = 0x8000_07D2;
        if counter == 0 {
            return;
        }
        for _ in 0..4 {
            let (mut size, mut n) = ((self.buffer.len() * 8) as u32, 0);
            match unsafe { (self.array)(counter, DOUBLE | OVER_100, &mut size, &mut n, self.buffer.as_mut_ptr()) } {
                MORE_DATA => self.buffer = vec![0; size as usize / 8 + 1024],
                0 => {
                    let list = unsafe { std::slice::from_raw_parts(self.buffer.as_ptr() as *const Value, n as usize) };
                    for v in list.iter().filter(|v| v.status <= 1 && !v.name.is_null()) {
                        let len = (0..512).take_while(|i| unsafe { *v.name.add(*i) } != 0).count();
                        f(&String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(v.name, len) }), v.value);
                    }
                    return;
                }
                _ => return,
            }
        }
    }
}
/// The card and the kind of engine in "pid_1234_luid_0x00000000_0x0000D1F2_phys_0_eng_0_engtype_3D".
fn instance(name: &str) -> Option<(u64, &str)> {
    let mut p = name.split_once("luid_")?.1.split('_');
    let mut hex = || u64::from_str_radix(p.next()?.trim_start_matches("0x"), 16).ok();
    let luid = hex()? << 32 | hex()?;
    Some((luid, name.split_once("engtype_").map_or("", |e| e.1)))
}

struct Reader {
    gdi: isize,
    counters: Option<Counters>,
    adapters: Vec<Adapter>,
    laptop: bool,
    /// Readings since the cards were listed.
    age: u32,
}
impl Reader {
    fn new() -> Reader {
        let gdi = library("gdi32.dll");
        Reader { gdi, counters: Counters::new(), adapters: adapters(gdi), laptop: has_battery(), age: 0 }
    }
    fn read(&mut self) -> Vec<Card> {
        let mut busy: HashMap<(u64, String), f64> = HashMap::new();
        let mut memory: HashMap<u64, (f64, f64)> = HashMap::new();
        if let Some(c) = &mut self.counters {
            unsafe { (c.collect)(c.query) };
            c.each(c.busy, |name, v| {
                if let Some((luid, engine)) = instance(name) {
                    *busy.entry((luid, engine.to_string())).or_default() += v;
                }
            });
            c.each(c.own, |name, v| _ = instance(name).map(|i| memory.entry(i.0).or_default().0 += v));
            c.each(c.shared, |name, v| _ = instance(name).map(|i| memory.entry(i.0).or_default().1 += v));
        }
        // a new driver gives a card another number, and there may be another card
        self.age += 1;
        let lost = self.adapters.iter().any(|a| !memory.contains_key(&a.luid)) && !memory.is_empty();
        if self.age >= if lost { 10 } else if self.adapters.is_empty() { 30 } else { 600 } {
            self.adapters = adapters(self.gdi);
            self.age = 0;
        }
        self.adapters
            .iter()
            .map(|a| {
                let most = busy.iter().filter(|(k, _)| k.0 == a.luid).map(|(_, v)| *v).fold(0.0, f64::max);
                let (own, shared) = memory.get(&a.luid).copied().unwrap_or_default();
                // one inside of the processor has little of its own and uses the memory of the PC
                let memory = if a.own >= 1 << 30 { (own as u64, a.own) } else { ((own + shared) as u64, a.own + a.shared) };
                let mut c = Card { name: a.name.clone(), busy: (most / 100.0).clamp(0.0, 1.0) as f32, memory, ..Default::default() };
                // (asking would keep it awake)
                if let Some(d) = a.driver.as_ref().filter(|d| !self.laptop || d.kind & SLEEPS == 0 || c.busy > 0.0) {
                    d.fill(&mut c);
                }
                c
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instances() {
        assert_eq!(instance("pid_1234_luid_0x00000001_0x0000D1F2_phys_0_eng_0_engtype_3D"), Some((0x1_0000_D1F2, "3D")));
        assert_eq!(instance("luid_0x00000000_0x0000D1F2_phys_0"), Some((0xD1F2, "")));
        assert_eq!(instance("x"), None);
    }
}
