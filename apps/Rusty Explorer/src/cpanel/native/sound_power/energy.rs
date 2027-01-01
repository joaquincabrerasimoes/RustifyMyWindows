//! What Windows recorded about energy: the battery's level and the energy each
//! app used, from its System Resource Usage Monitor (srumapi.dll, what the
//! Settings app and `powercfg /srumutil` read).
use super::*;
use crate::gfx;
use std::collections::HashMap;

// ------------------------------------------------------------------ the records

#[repr(C)]
struct RecordSet {
    count: u32,
    records: *const Record,
}
#[repr(C)]
struct Record {
    /// UTC.
    time: SYSTEMTIME,
    /// 0 = the path of a program or a plain name ("System"), 2 = full name of a package.
    app_kind: u32,
    app: *const u16,
    _reserved: u64,
    _user: *const c_void,
    count: u16,
    items: *const Item,
}
#[repr(C)]
struct Item {
    id: u16,
    /// 0 = u32, 1 = u64, 3 = bytes (`value` = how many).
    kind: u32,
    value: u64,
    data: *const u8,
}
const _: () = assert!(std::mem::size_of::<Record>() == 64 && std::mem::size_of::<Item>() == 24);

/// 100 ns.
const SECOND: u64 = 10_000_000;
const HOUR: u64 = 3600 * SECOND;
const DAY: u64 = 24 * HOUR;

fn utc(t: u64) -> SYSTEMTIME {
    let mut s = SYSTEMTIME::default();
    unsafe { FileTimeToSystemTime(&FILETIME::from_u64(t), &mut s) };
    s
}
/// Give `f` every record of a provider between two UTC times: (time, kind of app, app, items).
/// Returns the Win32 error.
fn records(provider: u32, flags: u32, from: u64, to: u64, mut f: impl FnMut(u64, u32, &str, &[Item])) -> u32 {
    type Query = unsafe extern "system" fn(u32, *const SYSTEMTIME, *const SYSTEMTIME, u32, *mut *mut RecordSet) -> u32;
    type Free = unsafe extern "system" fn(*mut RecordSet);
    // not on every Windows
    let (Some(q), Some(free)) = (dynproc("srumapi.dll", b"SruQueryStats\0"), dynproc("srumapi.dll", b"SruFreeRecordSet\0")) else { return 126 };
    unsafe {
        let (q, free): (Query, Free) = (std::mem::transmute(q), std::mem::transmute(free));
        let mut set: *mut RecordSet = std::ptr::null_mut();
        let r = q(provider, &utc(from), &utc(to), flags, &mut set);
        if r != 0 || set.is_null() {
            return r;
        }
        if !(*set).records.is_null() {
            for r in std::slice::from_raw_parts((*set).records, (*set).count as usize) {
                let mut t = FILETIME::default();
                if r.items.is_null() || SystemTimeToFileTime(&r.time, &mut t) == 0 {
                    continue;
                }
                let app = if r.app_kind <= 2 && !r.app.is_null() { from_ptr(r.app) } else { String::new() };
                f(t.to_u64(), r.app_kind, &app, std::slice::from_raw_parts(r.items, r.count as usize));
            }
        }
        free(set);
        0
    }
}

/// One stretch of an app's use, in millijoules.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Use {
    ms: u32,
    energy: u64,
    /// What the processor's own meter said (records of meters, not of apps).
    metered: u64,
    battery: bool,
    /// Its window could be seen, with the screen on.
    seen: bool,
}
fn decode(b: &[u8]) -> Option<Use> {
    let u32_at = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let (f, more) = (*b.first()?, *b.get(1)?);
    let (ms, present) = (u32_at(4)?, u32_at(8)?);
    let mut at = if more & 8 != 0 { 0x18 } else { 0x10 };
    let mut u = Use { ms, energy: 0, metered: 0, battery: f & 1 != 0, seen: f & 2 != 0 && (f >> 5) & 3 >= 2 };
    // the values there are, in the order of their bits
    for bit in 2..32 {
        if present & (1 << bit) == 0 {
            continue;
        }
        let v = u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?);
        at += 8;
        match bit {
            // loss, processor, chip, display, disk, network, mobile broadband, NPU, other
            2..=10 => u.energy = u.energy.saturating_add(v),
            12 => u.metered = v,
            _ => {}
        }
    }
    Some(u)
}

/// Share out what happened from `start` to `end` over the slots between `edges`.
fn spread(start: u64, end: u64, edges: &[u64], mut f: impl FnMut(usize, f64)) {
    for (i, e) in edges.windows(2).enumerate() {
        let (a, b) = (start.max(e[0]), end.min(e[1]));
        if start >= end {
            // no length: all in the slot it is in
            if start >= e[0] && start < e[1] {
                f(i, 1.0);
            }
        } else if a < b {
            f(i, (b - a) as f64 / (end - start) as f64);
        }
    }
}
/// Level at time `t`, on the line between the readings around it.
fn level_at(points: &[(u64, f64)], t: u64) -> Option<f64> {
    let i = points.partition_point(|p| p.0 <= t);
    let a = points.get(i.checked_sub(1)?)?;
    Some(match points.get(i) {
        Some(b) if b.0 > a.0 => a.1 + (b.1 - a.1) * (t - a.0) as f64 / (b.0 - a.0) as f64,
        _ => a.1,
    })
}

// ------------------------------------------------------------------ names

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn QueryDosDeviceW(name: *const u16, out: *mut u16, n: u32) -> u32;
}
/// ("\Device\HarddiskVolume3", "C:")
fn drives() -> Vec<(String, String)> {
    let mut v = vec![];
    for c in 'A'..='Z' {
        let d = format!("{c}:");
        let mut b = [0u16; 512];
        if unsafe { QueryDosDeviceW(wz(&d).as_ptr(), b.as_mut_ptr(), b.len() as u32) } != 0 {
            v.push((from_wz(&b), d));
        }
    }
    v
}
fn dos_path(p: &str, drives: &[(String, String)]) -> Option<String> {
    drives.iter().find_map(|(dev, d)| p.strip_prefix(dev.as_str()).filter(|r| r.starts_with('\\')).map(|r| format!("{d}{r}")))
}
/// Records of the same app under one key: services together, packages without their version.
fn app_key(kind: u32, app: &str) -> String {
    let low = app.to_lowercase();
    if kind == 2 {
        // name_version_architecture_resource_publisher
        let parts: Vec<&str> = app.split('_').collect();
        return format!("{}_{}", parts[0], parts[parts.len() - 1]);
    }
    if low.contains("\\svchost.exe") {
        return tr!("Windows services").into();
    }
    low
}
fn stem(path: &str) -> String {
    split_ext(file_name(path)).0.to_string()
}
fn app_name(kind: u32, app: &str, drives: &[(String, String)]) -> String {
    if kind == 2 {
        let key = format!("Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\Repository\\Packages\\{app}");
        let shown = reg_get_string(HKEY_CURRENT_USER, &key, "DisplayName").map(|s| wca::indirect_string(&s)).unwrap_or_default();
        if !shown.trim().is_empty() {
            return shown;
        }
        let id = app.split('_').next().unwrap_or(app);
        return id.rsplit('.').next().unwrap_or(id).to_string();
    }
    if app.to_lowercase().contains("\\svchost.exe") {
        return tr!("Windows services").into();
    }
    match app {
        "MemCompression" => return tr!("Memory compression").into(),
        "System" => return tr!("Windows kernel and drivers").into(),
        _ if !app.contains('\\') => return app.to_string(),
        _ => {}
    }
    dos_path(app, drives).and_then(|p| wca::file_description(&p)).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| stem(app))
}

// ------------------------------------------------------------------ reading

#[derive(Clone, Debug, Default, PartialEq)]
struct AppUse {
    name: String,
    energy: f64,
    seen: f64,
    battery: f64,
}
/// The last 24 hours or 7 days.
struct Period {
    /// UTC; one more than there are bars.
    edges: Vec<u64>,
    /// Energy of the apps, in mWh.
    energy: Vec<f64>,
    level_edges: Vec<u64>,
    /// Battery level (percent) at the end of each slot; empty without a battery.
    levels: Vec<Option<f64>>,
    apps: Vec<AppUse>,
    /// The processor's meter, in mWh.
    metered: f64,
}
struct Usage {
    periods: [Period; 2],
    /// False: only the apps of this user could be read.
    everyone: bool,
    /// The Win32 error when there is nothing to show.
    error: u32,
}

/// The edges of `n` slots of `step`, on the local clock; the last one holds `now`.
fn edges(now: u64, offset: i64, step: u64, n: usize) -> Vec<u64> {
    let local = (now as i64 + offset) as u64;
    let end = (local / step + 1) * step;
    (0..=n).map(|i| ((end - (n - i) as u64 * step) as i64 - offset) as u64).collect()
}
fn load() -> Usage {
    let now = now_filetime();
    let offset = {
        let mut f = FILETIME::default();
        unsafe { SystemTimeToFileTime(&filetime_to_local(now), &mut f) };
        // whole minutes: the conversion drops the fractions of the time
        let d = f.to_u64() as i64 - now as i64;
        let min = 60 * SECOND as i64;
        (d + d.signum() * min / 2) / min * min
    };
    let mut points: Vec<(u64, f64)> = vec![];
    records(4, 4, now - 8 * DAY, now, |t, _, _, items| {
        let get = |id: u16| items.iter().find(|i| i.id == id && i.kind <= 1).map(|i| i.value);
        // 3 = capacity when full, 4 = charge; 0 = the moment it was read
        if let (Some(full), Some(charge)) = (get(3).filter(|&f| f > 0), get(4)) {
            points.push((get(0).filter(|&e| e > 0).unwrap_or(t), (charge as f64 * 100.0 / full as f64).min(100.0)));
        }
    });
    points.sort_by_key(|p| p.0);
    let period = |step: u64, n: usize, level_step: u64, level_n: usize| {
        let level_edges = edges(now, offset, level_step, level_n);
        Period {
            edges: edges(now, offset, step, n),
            energy: vec![0.0; n],
            levels: if points.is_empty() { vec![] } else { level_edges[1..].iter().map(|&t| level_at(&points, t.min(now))).collect() },
            level_edges,
            apps: vec![],
            metered: 0.0,
        }
    };
    let mut periods = [period(HOUR, 24, HOUR, 24), period(DAY, 7, 3 * HOUR, 56)];

    // key -> (kind, app as recorded, what it used in each period)
    let mut apps: HashMap<String, (u32, String, [AppUse; 2])> = HashMap::new();
    let mut add = |t: u64, kind: u32, app: &str, items: &[Item]| {
        let Some(blob) = items.iter().find(|i| i.kind == 3 && !i.data.is_null()) else { return };
        let Some(u) = decode(unsafe { std::slice::from_raw_parts(blob.data, blob.value as usize) }) else { return };
        let meter = app.starts_with("EMI_");
        // its cores are part of the package
        if app.is_empty() || (meter && !app.ends_with("_PKG")) {
            return;
        }
        let mwh = if meter { u.metered.max(u.energy) } else { u.energy } as f64 / 3600.0;
        if mwh == 0.0 {
            return;
        }
        let start = t.saturating_sub(u.ms as u64 * 10_000);
        let e = (!meter).then(|| &mut apps.entry(app_key(kind, app)).or_insert_with(|| (kind, app.to_string(), Default::default())).2);
        let mut part = [0f64; 2];
        for (p, part) in periods.iter_mut().zip(&mut part) {
            let (edges, energy) = (&p.edges, &mut p.energy);
            spread(start, t, edges, |i, share| {
                *part += share;
                if !meter {
                    energy[i] += mwh * share;
                }
            });
            if meter {
                p.metered += mwh * *part;
            }
        }
        if let Some(e) = e {
            for (a, part) in e.iter_mut().zip(part) {
                a.energy += mwh * part;
                a.seen += if u.seen { mwh * part } else { 0.0 };
                a.battery += if u.battery { mwh * part } else { 0.0 };
            }
        }
    };
    let from = now - 7 * DAY;
    // 2 = every user, for administrators only; 1 = this user
    let mut error = records(7, 2, from, now, &mut add);
    let everyone = error == 0;
    if !everyone {
        error = records(7, 1, from, now, &mut add);
    }

    let drives = drives();
    let totals = [0, 1].map(|k| apps.values().map(|a| a.2[k].energy).sum::<f64>());
    for (kind, app, used) in apps.into_values() {
        // the name inside the file, only for those that matter: there can be thousands
        let big = (0..2).any(|k| used[k].energy * 1000.0 > totals[k]);
        let name = if big || kind == 2 { app_name(kind, &app, &drives) } else { stem(&app) };
        for (p, u) in periods.iter_mut().zip(used) {
            if u.energy <= 0.0 {
                continue;
            }
            match p.apps.iter_mut().find(|a| a.name.eq_ignore_ascii_case(&name)) {
                Some(a) => {
                    a.energy += u.energy;
                    a.seen += u.seen;
                    a.battery += u.battery;
                }
                None => p.apps.push(AppUse { name: name.clone(), ..u }),
            }
        }
    }
    Usage { periods, everyone, error }
}

// ------------------------------------------------------------------ drawing

/// "850 mWh", "12.3 Wh", "1.25 kWh"
fn energy_text(mwh: f64) -> String {
    match mwh {
        0.0 => "0".into(),
        v if v >= 1e6 => format!("{:.2} kWh", v / 1e6),
        v if v >= 1e5 => format!("{:.0} Wh", v / 1e3),
        v if v >= 1e3 => format!("{:.1} Wh", v / 1e3),
        v => format!("{v:.0} mWh"),
    }
}
/// A round number at or above `v`, for the top of the chart.
fn round_up(v: f64) -> f64 {
    if v <= 0.0 {
        return 1.0;
    }
    let p = 10f64.powf(v.log10().floor());
    [1.0, 2.0, 2.5, 5.0, 10.0].into_iter().map(|m| m * p).find(|&m| m >= v * 0.9999).unwrap_or(v)
}
fn share(part: f64, all: f64) -> String {
    match part * 100.0 / all.max(f64::MIN_POSITIVE) {
        s if s >= 1.0 => format!("{s:.0}%"),
        s if s > 0.0 => tr!("Less than 1%").into(),
        _ => "0%".into(),
    }
}

const U_PERIOD: u32 = 300;
const U_SORT: u32 = 301;
const U_MORE: u32 = 302;
const U_AGAIN: u32 = 303;
const U_LEVEL: u32 = 400; // + bar
const U_ENERGY: u32 = 500; // + bar
/// The ids of this part among the ones of the power pages.
pub const IDS: std::ops::Range<u32> = 300..600;

const PERIODS: [&str; 2] = ["Last 24 hours", "Last 7 days"];
const SORTS: [&str; 4] = ["Total use", "In use", "In the background", "On battery"];
const FEW: usize = 15;

pub struct Page {
    data: Load<Usage>,
    period: usize,
    sort: usize,
    more: bool,
}
impl Page {
    pub fn new(hwnd: HWND) -> Page {
        Page { data: Load::new(hwnd, load), period: 0, sort: 0, more: false }
    }

    /// Bars with a line above that says what the one under the mouse is.
    fn chart(p: &mut Pen, title: &str, edges: &[u64], vals: &[Option<f64>], top: f64, id: u32, text: &dyn Fn(f64) -> String) {
        let h = p.s(150);
        let r = gfx::rcw(p.x, p.y, p.w, h + p.s(62));
        p.card(&r, false);
        let n = vals.len() as i32;
        let hour_long = edges[1] - edges[0] < DAY;
        let week = edges[edges.len() - 1] - edges[0] > DAY + HOUR;
        let day = |t: u64| fmt_date_noyear_st(&filetime_to_local(t));
        let time = |t: u64| fmt_clock_st(&filetime_to_local(t), false);
        let hovered = (0..n as usize).find(|&i| p.hover == Some(Hot::Native(id + i as u32, false)));
        let info = hovered.map(|i| {
            let when = match (hour_long, week) {
                (false, _) => day(edges[i]),
                (_, true) => format!("{}, {} to {}", day(edges[i]), time(edges[i]), time(edges[i + 1])),
                _ => format!("{} to {}", time(edges[i]), time(edges[i + 1])),
            };
            format!("{when}: {}", vals[i].map_or(tr!("not recorded").into(), text))
        });
        let line = gfx::rcw(p.x + p.s(16), p.y + p.s(6), p.w - p.s(32), p.s(24));
        gfx::label(p.dc, info.as_deref().unwrap_or(title), &line, if info.is_some() { p.t.text } else { p.t.dim }, p.f.small);

        let right = p.s(62);
        let plot = gfx::rcw(p.x + p.s(16), p.y + p.s(38), p.w - p.s(24) - right, h - p.s(4));
        let (pw, ph) = (gfx::width(&plot), gfx::height(&plot));
        for k in 0..=2 {
            let y = plot.bottom - ph * k / 2;
            gfx::hline(p.dc, plot.left, plot.right, y, p.t.border);
            let l = gfx::rcw(plot.right + p.s(6), y - p.s(9), right, p.s(18));
            gfx::label(p.dc, &text(top * k as f64 / 2.0), &l, p.t.dim, p.f.small);
        }
        // a label every few bars, at the start of a day when they are days or parts of one
        let every = if !week { 4 } else if hour_long { 8 } else { 1 };
        for i in 0..n {
            let (l, e) = (plot.left + pw * i / n, plot.left + pw * (i + 1) / n);
            let start = filetime_to_local(edges[i as usize]);
            if let Some(v) = vals[i as usize] {
                let bh = (ph as f64 * (v / top).clamp(0.0, 1.0)) as i32;
                let space = p.s(if n > 30 { 2 } else { 4 });
                let c = if hovered == Some(i as usize) { gfx::blend(p.t.accent, p.t.text, 0.25) } else { p.t.accent };
                if bh > 0 {
                    gfx::round_fill(p.dc, &gfx::rc(l + space / 2, plot.bottom - bh, (e - space / 2).max(l + 1), plot.bottom), p.s(2).min(bh / 2), c);
                }
            }
            let at = if week && hour_long { start.wHour < 3 } else { i % every == 0 };
            if at {
                let s = if week { day(edges[i as usize]) } else { time(edges[i as usize]) };
                gfx::label(p.dc, &s, &gfx::rcw(l, plot.bottom + p.s(4), pw * every / n, p.s(18)), p.t.dim, p.f.small);
            }
            p.hots.push((gfx::rc(l, plot.top, e, plot.bottom), Hot::Native(id + i as u32, false)));
        }
        p.y = r.bottom + p.s(10);
    }

    pub fn draw(&self, p: &mut Pen, battery: bool) {
        let g = self.data.get();
        p.section(tr!("Usage"));
        let Some(u) = g.as_ref() else {
            p.para(tr!("Reading what Windows recorded. This takes a few seconds..."), p.t.dim);
            return;
        };
        let d = &u.periods[self.period];
        p.native_row(tr!("Show"), "", 0, Ctl::Combo(PERIODS[self.period].into()), true, U_PERIOD);
        p.gap(8);
        if !d.levels.is_empty() {
            Self::chart(p, tr!("Battery level"), &d.level_edges, &d.levels, 100.0, U_LEVEL, &|v| format!("{v:.0}%"));
        } else if battery {
            p.para(tr!("Windows hasn't recorded the battery level yet."), p.t.dim);
        }
        let total: f64 = d.apps.iter().map(|a| a.energy).sum();
        if total <= 0.0 {
            p.para(if u.error == 0 { tr!("Windows hasn't recorded the energy use of apps in this time.") } else { tr!("Windows can't give the energy use of apps on this PC.") }, p.t.dim);
            return;
        }
        let top = round_up(d.energy.iter().copied().fold(0.0, f64::max));
        let vals: Vec<Option<f64>> = d.energy.iter().map(|&v| Some(v)).collect();
        Self::chart(p, tr!("Energy used by apps and Windows"), &d.edges, &vals, top, U_ENERGY, &energy_text);
        p.kv(tr!("Apps and Windows"), &tf!("{0} (estimated by Windows)", energy_text(total)));
        if d.metered > 0.0 {
            p.kv(tr!("Processor"), &tf!("{0} (measured by the processor)", energy_text(d.metered)));
        }
        if !battery {
            p.para(tr!("This PC has no battery, so these are only the parts Windows can estimate (processor, disk, network, screen), not what the whole PC takes from the outlet."), p.t.dim);
        }

        p.section(tr!("Energy use per app"));
        if !u.everyone {
            p.para(tr!("Only your own apps are here. To include Windows and its services, Rusty Explorer has to run as administrator."), p.t.dim);
        }
        let sort = if battery { self.sort } else { self.sort.min(2) };
        p.native_row(tr!("Sort by"), "", 0, Ctl::Combo(SORTS[sort].into()), true, U_SORT);
        let of = |a: &AppUse| match sort {
            1 => a.seen,
            2 => a.energy - a.seen,
            3 => a.battery,
            _ => a.energy,
        };
        let mut list: Vec<&AppUse> = d.apps.iter().filter(|a| of(a) > 0.0).collect();
        list.sort_by(|a, b| of(b).total_cmp(&of(a)));
        let all: f64 = list.iter().map(|a| of(a)).sum();
        if list.is_empty() {
            p.para(tr!("Nothing was recorded."), p.t.dim);
        }
        for a in list.iter().take(if self.more { usize::MAX } else { FEW }) {
            let desc = tf!("{0}. In use: {1}, in the background: {2}", energy_text(a.energy), share(a.seen, a.energy), share(a.energy - a.seen, a.energy));
            p.native_row(&a.name, &desc, 0, Ctl::Text(share(of(a), all)), true, 0);
        }
        if list.len() > FEW {
            p.native_row(&if self.more { tr!("Show fewer apps").to_string() } else { tf!("{0} more apps", list.len() - FEW) }, "", 0, Ctl::Button(if self.more { tr!("Show less") } else { tr!("Show all") }.into()), true, U_MORE);
        }
        p.native_row(tr!("Read the records again"), tr!("Windows adds to them every few minutes"), 0, Ctl::Button(tr!("Refresh").into()), true, U_AGAIN);
    }

    pub fn act(&mut self, id: u32, battery: bool, hwnd: HWND, x: i32, y: i32) {
        match id {
            U_PERIOD => {
                if let Some(i) = choose(hwnd, x, y, &PERIODS.map(String::from), Some(self.period)) {
                    self.period = i;
                }
            }
            U_SORT => {
                let names: Vec<String> = SORTS[..if battery { 4 } else { 3 }].iter().map(|s| s.to_string()).collect();
                if let Some(i) = choose(hwnd, x, y, &names, Some(self.sort)) {
                    self.sort = i;
                }
            }
            U_MORE => self.more = !self.more,
            U_AGAIN => self.data.again(hwnd, load),
            _ => return,
        }
        invalidate(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::super::levels::Levels;
    use super::*;
    use crate::gfx::Fonts;

    fn blob(flags: u8, more: u8, ms: u32, vals: &[(u32, u64)]) -> Vec<u8> {
        let mut b = vec![flags, more, 0, 0];
        b.extend(ms.to_le_bytes());
        b.extend(vals.iter().fold(0u32, |m, v| m | 1 << v.0).to_le_bytes());
        b.resize(if more & 8 != 0 { 0x18 } else { 0x10 }, 0);
        vals.iter().for_each(|v| b.extend(v.1.to_le_bytes()));
        b
    }
    #[test]
    fn decode_records() {
        // on battery, screen on, in focus: processor 5, display 7; 19 isn't part of the total
        let u = decode(&blob(0b0110_0011, 0, 60_000, &[(3, 5), (5, 7), (19, 100)])).unwrap();
        assert_eq!(u, Use { ms: 60_000, energy: 12, metered: 0, battery: true, seen: true });
        let u = decode(&blob(0b0010_0010, 8, 1, &[(12, 9)])).unwrap();
        assert_eq!(u, Use { ms: 1, energy: 0, metered: 9, battery: false, seen: false });
        // cut short
        let b = blob(0, 0, 1, &[(3, 5)]);
        assert_eq!(decode(&b[..b.len() - 1]), None);
        assert_eq!(decode(&[]), None);
    }
    #[test]
    fn spread_over_slots() {
        let mut v = [0.0; 3];
        spread(5, 25, &[0, 10, 20, 30], |i, s| v[i] += s);
        assert_eq!(v, [0.25, 0.5, 0.25]);
        let mut v = [0.0; 2];
        spread(12, 12, &[0, 10, 20], |i, s| v[i] += s);
        assert_eq!(v, [0.0, 1.0]);
        spread(30, 40, &[0, 10, 20], |_, _| panic!());
    }
    #[test]
    fn levels_between_readings() {
        let p = [(10, 100.0), (20, 50.0)];
        assert_eq!(level_at(&p, 5), None);
        assert_eq!(level_at(&p, 15), Some(75.0));
        assert_eq!(level_at(&p, 30), Some(50.0));
    }
    #[test]
    fn slots_follow_the_local_clock() {
        // 3 hours behind UTC: the last day starts at 03:00 UTC
        let e = edges(100 * DAY + 12 * HOUR, -(3 * HOUR as i64), DAY, 7);
        assert_eq!(e.len(), 8);
        assert_eq!((e[6], e[7]), (100 * DAY + 3 * HOUR, 101 * DAY + 3 * HOUR));
    }
    /// Prints what Windows recorded on this PC (reads only).
    #[test]
    #[ignore]
    fn energy_records_here() {
        com_init();
        let t = std::time::Instant::now();
        let u = load();
        println!("error {} everyone {} in {:?}", u.error, u.everyone, t.elapsed());
        for p in &u.periods {
            println!("bars {:?}\nlevels {:?}\nprocessor {}", p.energy.iter().map(|&v| energy_text(v)).collect::<Vec<_>>(), p.levels, energy_text(p.metered));
            let mut a: Vec<_> = p.apps.iter().collect();
            a.sort_by(|a, b| b.energy.total_cmp(&a.energy));
            println!("{} apps", a.len());
            a.iter().take(15).for_each(|a| println!("  {} {} seen {}", a.name, energy_text(a.energy), energy_text(a.seen)));
        }
    }
    /// Draws the page with this PC's records to %RE_SHOT% (a .png).
    #[test]
    #[ignore]
    fn energy_shot() {
        com_init();
        let mut u = load();
        for p in &mut u.periods {
            p.levels = (0..p.level_edges.len() - 1).map(|i| (i > 5).then(|| 100.0 - (i * 7 % 80) as f64)).collect();
        }
        let page = Page { data: Load(Arc::new(Mutex::new(Some(u)))), period: 1, sort: 0, more: false };
        let (fonts, mut hots) = (Fonts::new(96), vec![]);
        gfx::draw_to_png(&std::env::var("RE_SHOT").unwrap(), 900, 1500, |dc, r| {
            let t = gfx::theme();
            gfx::fill(dc, &r, t.bg);
            let mut p = Pen { dc, t, f: &fonts, dpi: 96, hots: &mut hots, hover: Some(Hot::Native(U_ENERGY + 3, false)), x: 20, w: 860, y: 10, clip: r, reserve: 0, look: 0, names: None, titled: false, icon_at: None, cards: Default::default(), sliders: Default::default() };
            Levels::new(0).draw(&mut p, "x", true, 0, 1);
            page.draw(&mut p, true);
        });
    }
    #[test]
    fn names_and_numbers() {
        let d = [("\\Device\\HarddiskVolume3".to_string(), "C:".to_string())];
        assert_eq!(dos_path("\\Device\\HarddiskVolume3\\a\\b.exe", &d).as_deref(), Some("C:\\a\\b.exe"));
        assert_eq!(dos_path("\\Device\\HarddiskVolume33\\b.exe", &d), None);
        assert_eq!(app_key(2, "Microsoft.YourPhone_1.2.3.0_x64__8wekyb3d8bbwe"), "Microsoft.YourPhone_8wekyb3d8bbwe");
        assert_eq!(app_key(0, "\\Device\\HarddiskVolume3\\Windows\\System32\\svchost.exe [a] [b]"), "Windows services");
        assert_eq!((round_up(0.0), round_up(12.0), round_up(100.0), round_up(210.0)), (1.0, 20.0, 100.0, 250.0));
        assert_eq!(energy_text(1500.0), "1.5 Wh");
    }
}
