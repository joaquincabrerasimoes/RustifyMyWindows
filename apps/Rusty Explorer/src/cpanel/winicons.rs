//! The colored icons of Windows' Settings app. They are read from this PC's Windows (its resource
//! file holds them as PNGs in several sizes); nothing of Microsoft's is copied into the program.
//! Without the file, or in a Windows that keeps them elsewhere, the glyphs of the icon font stay.
use crate::thumbs::{self, Thumb};
use std::collections::HashMap;
use std::fs::File;
use std::os::windows::fs::FileExt;
use std::sync::{Arc, Mutex, OnceLock};

const FILE: &str = r"%SystemRoot%\SystemResources\Windows.UI.SettingsAppThreshold\Windows.UI.SettingsAppThreshold.pri";
const APP: &str = r"%SystemRoot%\ImmersiveControlPanel\images\logo.targetsize-48_altform-unplated.png";
/// The Settings app's own icon.
pub const SETTINGS_APP: &str = "app";

/// (name, width, PNG file)
type Png = (String, u32, Vec<u8>);
static PNGS: OnceLock<Vec<Png>> = OnceLock::new();
type Made = HashMap<(&'static str, i32), Option<Arc<Thumb>>>;
static MADE: Mutex<Option<Made>> = Mutex::new(None);

/// The icon of a group of Settings pages (its id in settings.txt).
pub fn of_group(id: &str) -> &'static str {
    match id.trim_start_matches("SettingsPageGroup") {
        "PCSystem" => "System",
        "Devices" => "Bluetooth",
        "Network" => "Network",
        "Personalization" => "Personalize",
        "Apps" => "Apps",
        "Accounts" => "Accounts",
        "TimeRegion" => "TimeLanguage",
        "Gaming" => "Gaming",
        "EaseOfAccess" => "Accessibility",
        "Privacy" | "Privacy2" | "Security" => "Security",
        "Restore" => "WindowsUpdate",
        _ => "",
    }
}

/// Read them from the disk (on a thread, once).
pub fn load() {
    PNGS.get_or_init(|| {
        let mut v = File::open(crate::util::expand_env(FILE)).ok().and_then(|f| read(&f)).unwrap_or_default();
        debug!("Settings icons: {}", v.len());
        if let Ok(b) = std::fs::read(crate::util::expand_env(APP)) {
            v.push((SETTINGS_APP.into(), 48, b));
        }
        v
    });
}

/// One of them at `px` pixels; None before `load` is done or when Windows doesn't have it.
pub fn get(name: &'static str, px: i32) -> Option<Arc<Thumb>> {
    let all = PNGS.get()?;
    let mut g = MADE.lock().unwrap();
    g.get_or_insert_with(HashMap::new)
        .entry((name, px))
        .or_insert_with(|| {
            let of = || all.iter().filter(|p| p.0 == name);
            // the size asked for, or the next larger one made smaller
            let best = of().filter(|p| p.1 as i32 >= px).min_by_key(|p| p.1).or_else(|| of().max_by_key(|p| p.1))?;
            thumbs::from_memory(&best.2, px).map(Arc::new)
        })
        .clone()
}

// ------------------------------------------------------------------ the resource file (.pri)
fn n16(b: &[u8], o: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?) as usize)
}
fn n32(b: &[u8], o: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?) as usize)
}
fn part(f: &File, at: usize, len: usize) -> Option<Vec<u8>> {
    let mut b = vec![0u8; Some(len).filter(|l| *l < 32 << 20)?];
    f.seek_read(&mut b, at as u64).ok().filter(|n| *n == len)?;
    Some(b)
}

/// The file is a table of sections: the tree of names, the map from each name to its variants
/// (sizes, contrast), and the data. Only the parts needed are read.
fn read(f: &File) -> Option<Vec<Png>> {
    let head = part(f, 0, 32)?;
    if !head.starts_with(b"mrm_pri") {
        return None;
    }
    let (toc, base, count) = (n32(&head, 16)?, n32(&head, 20)?, n16(&head, 24)?);
    let table = part(f, toc, count * 32)?;
    // the contents of a section, after its header
    let section = |i: usize| Some((base + n32(&table, i * 32 + 24)? + 32, n32(&table, i * 32 + 28)?.checked_sub(32)?));
    let find = |id: &[u8]| (0..count).find(|i| table[i * 32..].starts_with(id));

    // names
    let i = find(b"[mrm_hschema")?;
    let (at, len) = section(i)?;
    let b = part(f, at, len)?;
    let (unique, name) = (n16(&b, 2)?, n16(&b, 4)?);
    let named = table[i * 32..].starts_with(b"[mrm_hschemaex]");
    let long = named && b.get(8..24)?.starts_with(b"[def_hnamesx]");
    let mut o = if named { 24 } else { 8 } + 20 + (unique + name) * 2 + 6;
    let (nodes, scopes, items, wide) = (n32(&b, o)?, n32(&b, o + 4)?, n32(&b, o + 8)?, n32(&b, o + 12)?);
    o += if long { 24 } else { 20 };
    let list = o;
    let text = list + nodes * 12 + scopes * 8 + items * 2;
    let label = |i: usize| -> Option<String> {
        let e = list + i * 12;
        let (len, flags) = (*b.get(e + 6)? as usize, *b.get(e + 7)? as usize);
        let at = n16(&b, e + 8)? | (flags & 15) << 16;
        if flags & 0x20 != 0 {
            Some(String::from_utf8_lossy(b.get(text + wide * 2 + at..)?.get(..len)?).into_owned())
        } else {
            (0..len).map(|k| n16(&b, text + (at + k) * 2).map(|c| c as u16)).collect::<Option<Vec<u16>>>().map(|v| String::from_utf16_lossy(&v))
        }
    };
    let mut wanted: Vec<(usize, String)> = vec![];
    for i in 0..nodes {
        let e = list + i * 12;
        // things, not folders, called *.png
        if b.get(e + 7)? & 0x10 != 0 || !(8..=20).contains(b.get(e + 6)?) {
            continue;
        }
        let Some(n) = label(i).and_then(|l| l.strip_suffix(".png").map(str::to_string)) else { continue };
        // in Assets\Icons, or its folder for the normal contrast
        let up = n16(&b, e)?;
        let mut dir = label(up)?;
        if dir == "ContrastStandard" {
            dir = label(n16(&b, list + up * 12)?)?;
        }
        if dir == "Icons" {
            wanted.push((n16(&b, e + 10)?, n));
        }
    }

    // from an item to its variants
    let (at, len) = section(find(b"[mrm_res_map")?)?;
    let b = part(f, at, len)?;
    let (refs, types, maps, groups, infos, variants) = (n16(&b, 6)?, n16(&b, 10)?, n16(&b, 12)?, n16(&b, 14)?, n32(&b, 16)?, n32(&b, 20)?);
    let kinds = 32 + refs;
    let map = kinds + types * 8;
    let group = map + maps * 4;
    let info = group + groups * 4;
    let variant = info + infos * 4;
    let mut out = vec![];
    for (item, name) in wanted {
        let slot = (0..maps).find_map(|m| {
            let (first, g) = (n16(&b, map + m * 4)?, n16(&b, map + m * 4 + 2)?);
            let (n, start) = (n16(&b, group + g * 4)?, n16(&b, group + g * 4 + 2)?);
            (item >= first && item < first + n).then(|| start + item - first)
        });
        let Some(first) = slot.and_then(|s| n16(&b, info + s * 4 + 2)) else { continue };
        // up to where the next item's begin
        let end = (0..infos).filter_map(|s| n16(&b, info + s * 4 + 2)).filter(|v| *v > first).min().unwrap_or(variants);
        for v in first..end.min(first + 64) {
            let e = variant + v * 8;
            // 1: in a data section, 2: as a file
            if *b.get(e)? != 1 || n32(&b, kinds + *b.get(e + 1)? as usize * 8 + 4)? != 2 {
                continue;
            }
            if let Some(png) = data(f, section(n16(&b, e + 6)?)?.0, n16(&b, e + 4)?) {
                out.push((name.clone(), u32::from_be_bytes(png[16..20].try_into().ok()?), png));
            }
        }
    }
    Some(out)
}
/// Item `i` of a data section, when it is a PNG. The small ones come first, with 16-bit sizes.
fn data(f: &File, at: usize, i: usize) -> Option<Vec<u8>> {
    let h = part(f, at, 12)?;
    let (small, large) = (n16(&h, 4)?, n16(&h, 6)?);
    let (o, n) = if i < small {
        let e = part(f, at + 12 + i * 4, 4)?;
        (n16(&e, 0)?, n16(&e, 2)?)
    } else {
        let e = part(f, at + 12 + small * 4 + (i - small) * 8, 8)?;
        (n32(&e, 0)?, n32(&e, 4)?)
    };
    let b = part(f, at + 12 + small * 4 + large * 8 + o, Some(n).filter(|n| *n < 1 << 20)?)?;
    (b.len() > 32 && b.starts_with(b"\x89PNG")).then_some(b)
}

#[cfg(test)]
mod tests {
    #[test]
    fn icons_of_this_windows() {
        super::load();
        crate::util::com_init();
        // a Windows without the file is fine; one with it must give all of them
        if super::PNGS.get().unwrap().len() < 2 {
            return;
        }
        for c in &super::super::engine::catalogue().cats {
            let n = super::of_group(c.id);
            assert_eq!(super::get(n, 20).map(|t| (t.w, t.h)), Some((20, 20)), "{} {n}", c.id);
        }
    }
}
