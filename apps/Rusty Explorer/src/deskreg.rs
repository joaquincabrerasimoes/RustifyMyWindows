//! The places of the desktop's icons, where Windows Explorer keeps them: whoever changes from one to the other
//! finds every icon where it was.
//!
//! `HKCU\Software\Microsoft\Windows\Shell\Bags\1\Desktop`:
//! * `IconLayouts` (binary, little endian): 24 bytes of header; the names (count u64, then each one: length u64 in
//!   UTF-16 units with its NUL, text); the arrangements (count u64). An arrangement: u32, key (length u64, text), the
//!   screens (count u64), and in all but the first one a u32 for each screen. A screen: u32, x and y i32, columns and
//!   rows u32, primary u32, the icons (count u64), each one: column f32, row f32, number of its name u16.
//!   The first arrangement is the one in use; the others are for screens that were connected before.
//! * A name is the file's name with its extension, `>` and two more characters: `\ ` for a folder, two spaces
//!   otherwise. Windows' own icons are `::{class}`.
//! * `FFlags`: 1 = auto arrange, 4 = align to grid. `IconSize`: at 96 DPI.
use crate::deskgrid::Place;
use crate::sys::*;
use crate::util::*;
use std::collections::HashMap;

const KEY: &str = r"Software\Microsoft\Windows\Shell\Bags\1\Desktop";
const AUTO_ARRANGE: u32 = 1;
const SNAP: u32 = 4;
/// What Explorer writes before every arrangement and screen.
const TAG: u32 = 0x0001_0002;

#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    tag: u32,
    at: (i32, i32),
    pub cols: u32,
    pub rows: u32,
    pub primary: bool,
    /// Column, row and number of the name.
    icons: Vec<(f32, f32, u16)>,
}
impl Screen {
    pub fn new(cols: i32, rows: i32, primary: bool) -> Screen {
        Screen { tag: TAG, at: (0, 0), cols: cols.max(1) as u32, rows: rows.max(1) as u32, primary, icons: vec![] }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Arrangement {
    tag: u32,
    key: Vec<u16>,
    screens: Vec<Screen>,
    /// Not in the first one: which of its screens each one is.
    same_as: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq)]
struct File {
    head: [u8; 24],
    /// With their NUL.
    names: Vec<Vec<u16>>,
    arrangements: Vec<Arrangement>,
}

struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (a, rest) = self.0.split_at_checked(N)?;
        self.0 = rest;
        a.try_into().ok()
    }
    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }
    fn f32(&mut self) -> Option<f32> {
        self.take().map(f32::from_le_bytes)
    }
    /// A number of things of at least `size` bytes each: never more than there is room for.
    fn count(&mut self, size: usize) -> Option<usize> {
        let n = usize::try_from(self.take().map(u64::from_le_bytes)?).ok()?;
        (n <= self.0.len() / size).then_some(n)
    }
    fn text(&mut self) -> Option<Vec<u16>> {
        let n = self.count(2)?;
        (0..n).map(|_| self.take().map(u16::from_le_bytes)).collect()
    }
    fn screen(&mut self) -> Option<Screen> {
        let tag = self.u32()?;
        let at = (self.u32()? as i32, self.u32()? as i32);
        let (cols, rows, primary) = (self.u32()?, self.u32()?, self.u32()? != 0);
        let n = self.count(10)?;
        let icons = (0..n).map(|_| Some((self.f32()?, self.f32()?, u16::from_le_bytes(self.take()?)))).collect::<Option<_>>()?;
        Some(Screen { tag, at, cols, rows, primary, icons })
    }
}

/// None when it isn't what this module knows: then it is replaced by the first change.
fn parse(data: &[u8]) -> Option<File> {
    let mut r = Reader(data);
    let head = r.take()?;
    let n = r.count(8)?;
    let names = (0..n).map(|_| r.text()).collect::<Option<Vec<_>>>()?;
    let n = r.count(20)?;
    let mut arrangements = vec![];
    for i in 0..n {
        let (tag, key) = (r.u32()?, r.text()?);
        let screens = (0..r.count(32)?).map(|_| r.screen()).collect::<Option<Vec<_>>>()?;
        let same_as = if i == 0 { vec![] } else { screens.iter().map(|_| r.u32()).collect::<Option<_>>()? };
        arrangements.push(Arrangement { tag, key, screens, same_as });
    }
    let whole = r.0.is_empty() && !arrangements.is_empty();
    whole.then_some(File { head, names, arrangements })
}

fn format(f: &File) -> Vec<u8> {
    fn text(o: &mut Vec<u8>, t: &[u16]) {
        o.extend((t.len() as u64).to_le_bytes());
        o.extend(t.iter().flat_map(|c| c.to_le_bytes()));
    }
    let mut o = f.head.to_vec();
    o.extend((f.names.len() as u64).to_le_bytes());
    f.names.iter().for_each(|n| text(&mut o, n));
    o.extend((f.arrangements.len() as u64).to_le_bytes());
    for a in &f.arrangements {
        o.extend(a.tag.to_le_bytes());
        text(&mut o, &a.key);
        o.extend((a.screens.len() as u64).to_le_bytes());
        for s in &a.screens {
            for v in [s.tag, s.at.0 as u32, s.at.1 as u32, s.cols, s.rows, s.primary as u32] {
                o.extend(v.to_le_bytes());
            }
            o.extend((s.icons.len() as u64).to_le_bytes());
            for (col, row, name) in &s.icons {
                o.extend(col.to_le_bytes());
                o.extend(row.to_le_bytes());
                o.extend(name.to_le_bytes());
            }
        }
        a.same_as.iter().for_each(|v| o.extend(v.to_le_bytes()));
    }
    o
}

/// "Name.txt>  " -> "name.txt"
fn key_of(name: &[u16]) -> String {
    let s = from_wz(name);
    s.rsplit_once('>').map_or(s.as_str(), |x| x.0).to_lowercase()
}

/// Where the icons are, as Windows Explorer left it or as it will find it.
#[derive(Default)]
pub struct Store {
    file: Option<File>,
    /// The screens the places are on.
    pub screens: Vec<Screen>,
    /// By the icon's key: its file name in lower case, or `::{class}`.
    pub places: HashMap<String, Place>,
}
impl Store {
    pub fn load() -> Store {
        let data = reg_get_binary(HKEY_CURRENT_USER, KEY, "IconLayouts").unwrap_or_default();
        let file = parse(&data);
        if file.is_none() && !data.is_empty() {
            warn!("desktop: the layout of the icons in the registry ({} bytes) can't be read", data.len());
        }
        let mut s = Store { screens: vec![], places: HashMap::new(), file };
        let Some(f) = &s.file else { return s };
        let used = f.arrangements.iter().find(|a| a.screens.iter().any(|x| !x.icons.is_empty())).unwrap_or(&f.arrangements[0]);
        for (screen, x) in used.screens.iter().enumerate() {
            for &(col, row, n) in &x.icons {
                if let Some(name) = f.names.get(n as usize).filter(|_| col.is_finite() && row.is_finite()) {
                    s.places.insert(key_of(name), Place { screen, col, row });
                }
            }
        }
        s.screens = used.screens.clone();
        info!("desktop: {} icons have a place in the registry, on {} screen(s)", s.places.len(), s.screens.len());
        s
    }

    /// The screen of the layout for each area (its columns and rows, the primary one first). None: a new one.
    pub fn screens_of(&self, areas: &[(i32, i32)]) -> Vec<Option<usize>> {
        let mut out = vec![None; areas.len()];
        if let Some(first) = out.first_mut() {
            *first = self.screens.iter().position(|s| s.primary).or((!self.screens.is_empty()).then_some(0));
        }
        for i in 1..areas.len() {
            let (c, r) = areas[i];
            let free = (0..self.screens.len()).filter(|n| !out.contains(&Some(*n)));
            out[i] = free.min_by_key(|&n| (self.screens[n].cols as i32).abs_diff(c) + (self.screens[n].rows as i32).abs_diff(r));
        }
        out
    }

    /// Write it for these icons: their key and their name as Explorer writes it.
    pub fn save(&mut self, icons: &[(String, String)]) {
        let old = self.file.take();
        let mut names: Vec<Vec<u16>> = vec![];
        let mut screens = self.screens.clone();
        screens.iter_mut().for_each(|s| s.icons.clear());
        for (key, name) in icons {
            let Some(p) = self.places.get(key) else { continue };
            let Some(s) = screens.get_mut(p.screen).filter(|_| names.len() < u16::MAX as usize) else { continue };
            s.icons.push((p.col, p.row, names.len() as u16));
            // as it was there, when it was
            let known = old.as_ref().and_then(|f| f.names.iter().find(|n| key_of(n) == *key));
            names.push(known.cloned().unwrap_or_else(|| wz(name)));
        }
        let mut arrangements = vec![Arrangement { tag: TAG, key: vec![], screens, same_as: vec![] }];
        let mut head = [0; 24];
        // the version of the format
        head[16..].copy_from_slice(&[3, 0, 1, 0, 1, 0, 1, 0]);
        if let Some(f) = old {
            head = f.head;
            let first = &f.arrangements[0];
            (arrangements[0].tag, arrangements[0].key) = (first.tag, first.key.clone());
            // the ones for other screens point at the screens of the first one
            if first.screens.len() == arrangements[0].screens.len() {
                for mut a in f.arrangements.into_iter().skip(1) {
                    for s in &mut a.screens {
                        s.icons.retain_mut(|i| {
                            let Some(name) = f.names.get(i.2 as usize) else { return false };
                            let at = names.iter().position(|n| n == name).unwrap_or(names.len());
                            if at == names.len() {
                                if at >= u16::MAX as usize {
                                    return false;
                                }
                                names.push(name.clone());
                            }
                            i.2 = at as u16;
                            true
                        });
                    }
                    arrangements.push(a);
                }
            }
        }
        let file = File { head, names, arrangements };
        // a test shell runs beside the real one
        if !crate::app::test_mode() {
            keep_original();
        }
        if !crate::app::test_mode() && !reg_put(HKEY_CURRENT_USER, KEY, "IconLayouts", 3 /*REG_BINARY*/, &format(&file)) {
            warn!("desktop: the layout of the icons can't be written");
        }
        self.screens = file.arrangements[0].screens.clone();
        self.file = Some(file);
    }
}

/// The layout as Windows Explorer had it before we wrote ours for the first time, in our folder.
fn keep_original() {
    let path = join_path(&crate::config::config_dir(), "windows-icon-layout.bin");
    if path_exists(&path) {
        return;
    }
    if let Some(data) = reg_get_binary(HKEY_CURRENT_USER, KEY, "IconLayouts").filter(|d| !d.is_empty()) {
        let _ = std::fs::create_dir_all(crate::config::config_dir());
        if let Err(e) = std::fs::write(&path, data) {
            warn!("desktop: the layout Windows had can't be kept: {e}");
        }
    }
}

/// (auto arrange, align to grid), as Windows Explorer has them. None: it never kept them.
pub fn flags() -> Option<(bool, bool)> {
    reg_get_dword(HKEY_CURRENT_USER, KEY, "FFlags").map(|f| (f & AUTO_ARRANGE != 0, f & SNAP != 0))
}
pub fn set_flags(auto: bool, snap: bool) {
    // without the value Explorer has its own defaults: only change what is there
    let Some(old) = reg_get_dword(HKEY_CURRENT_USER, KEY, "FFlags").filter(|_| !crate::app::test_mode()) else { return };
    let bit = |on: bool, b: u32| if on { b } else { 0 };
    let new = old & !(AUTO_ARRANGE | SNAP) | bit(auto, AUTO_ARRANGE) | bit(snap, SNAP);
    if new != old {
        reg_put(HKEY_CURRENT_USER, KEY, "FFlags", REG_DWORD, &new.to_le_bytes());
    }
}
/// The size of the icons at 96 DPI.
pub fn icon_size() -> i32 {
    reg_get_dword(HKEY_CURRENT_USER, KEY, "IconSize").map_or(48, |v| v.clamp(16, 256) as i32)
}
pub fn set_icon_size(px: i32) {
    if !crate::app::test_mode() {
        reg_put(HKEY_CURRENT_USER, KEY, "IconSize", REG_DWORD, &(px as u32).to_le_bytes());
    }
}
/// The width of a column at 96 DPI with icons of 48 pixels.
pub fn spacing() -> i32 {
    // in twentieths of a point, negative
    let v = reg_get_string(HKEY_CURRENT_USER, r"Control Panel\Desktop\WindowMetrics", "IconSpacing").and_then(|s| s.trim().parse::<i32>().ok());
    v.map_or(75, |v| if v < 0 { v / -15 } else { v }).clamp(32, 182)
}
