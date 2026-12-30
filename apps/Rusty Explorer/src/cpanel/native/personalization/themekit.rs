//! What a theme has besides pictures and colours: the sounds and the icons of the desktop, and
//! the theme pack, a cabinet with the .theme file and the files it names.
use super::*;

// ------------------------------------------------------------------ sounds
const SCHEMES: &str = r"AppEvents\Schemes";
fn subkeys(path: &str) -> Vec<String> {
    Key::open(HKEY_CURRENT_USER, path, 0).map(|k| k.subkeys().into_iter().map(|s| s.0).collect()).unwrap_or_default()
}
fn text(path: &str, value: &str) -> String {
    reg_get_string(HKEY_CURRENT_USER, path, value).unwrap_or_default()
}
/// Every (program, event) that can have a sound.
fn events() -> Vec<(String, String)> {
    let apps = format!("{SCHEMES}\\Apps");
    subkeys(&apps).into_iter().flat_map(|a| subkeys(&format!("{apps}\\{a}")).into_iter().map(move |e| (a.clone(), e))).collect()
}
/// The theme's sound scheme, then the sounds it gives one by one.
pub fn apply_sounds(i: &Ini, theme: &str) {
    if let Some(name) = i.get("Sounds", "SchemeName") {
        let id = subkeys(&format!("{SCHEMES}\\Names")).into_iter().find(|id| same_scheme(id, name) || same_scheme(&text(&format!("{SCHEMES}\\Names\\{id}"), ""), name));
        if let Some(id) = id {
            for (a, e) in events() {
                let k = format!("{SCHEMES}\\Apps\\{a}\\{e}");
                reg_set_string(HKEY_CURRENT_USER, &format!("{k}\\.Current"), "", &text(&format!("{k}\\{id}"), ""));
            }
            reg_set_string(HKEY_CURRENT_USER, SCHEMES, "", &id);
        }
    }
    for (sec, k, v) in &i.0 {
        if k.eq_ignore_ascii_case("DefaultValue") && is_sound_section(sec) {
            reg_set_string(HKEY_CURRENT_USER, sec, "", &if v.is_empty() { String::new() } else { theme_file(theme, v) });
        }
    }
}
/// Windows names its schemes "@mmres.dll,-800" in the registry and with the whole path in themes.
fn same_scheme(a: &str, b: &str) -> bool {
    let short = |s: &str| if s.starts_with('@') { file_name(s).trim_start_matches('@').to_lowercase() } else { s.trim().to_lowercase() };
    short(a) == short(b)
}
/// "appevents\schemes\apps\<program>\<event>\.current": nothing else of the registry is written.
fn is_sound_section(s: &str) -> bool {
    let p: Vec<&str> = s.split('\\').collect();
    p.len() == 6 && p[0] == "appevents" && p[1] == "schemes" && p[2] == "apps" && p[5] == ".current" && !p[3].is_empty() && !p[4].is_empty()
}
/// The sounds of now, for a .theme file.
fn sounds_text(name_file: &mut dyn FnMut(&str, &str) -> String) -> String {
    let mut s = String::new();
    let id = text(SCHEMES, "");
    let name = text(&format!("{SCHEMES}\\Names\\{id}"), "");
    if !name.is_empty() {
        s.push_str(&format!("[Sounds]\r\nSchemeName={name}\r\n\r\n"));
    }
    for (a, e) in events() {
        let k = format!("{SCHEMES}\\Apps\\{a}\\{e}\\.Current");
        if reg_get_string(HKEY_CURRENT_USER, &k, "").is_some() {
            s.push_str(&format!("[{k}]\r\nDefaultValue={}\r\n\r\n", name_file(tr!("Sounds"), &text(&k, ""))));
        }
    }
    s
}

// ------------------------------------------------------------------ desktop icons
const CLSIDS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\CLSID";
/// (name, class, value, Windows' own icon). A value "" is the key's default.
pub const ICONS: [(&str, &str, &str, &str); 6] = [
    ("Computer", "{20D04FE0-3AEA-1069-A2D8-08002B30309D}", "", r"%SystemRoot%\System32\imageres.dll,-109"),
    ("User's Files", "{59031A47-3F72-44A7-89C5-5595FE6B30EE}", "", r"%SystemRoot%\System32\imageres.dll,-123"),
    ("Network", "{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}", "", r"%SystemRoot%\System32\imageres.dll,-25"),
    ("Recycle Bin (full)", "{645FF040-5081-101B-9F08-00AA002F954E}", "full", r"%SystemRoot%\System32\imageres.dll,-54"),
    ("Recycle Bin (empty)", "{645FF040-5081-101B-9F08-00AA002F954E}", "empty", r"%SystemRoot%\System32\imageres.dll,-55"),
    ("Control Panel", "{5399E694-6CE5-4D6C-8FCE-1D8870FDCBA0}", "", r"%SystemRoot%\System32\imageres.dll,-27"),
];
fn icon_key(class: &str) -> String {
    format!("{CLSIDS}\\{class}\\DefaultIcon")
}
/// "file,number" as it is now, if it isn't Windows' own.
fn custom(i: usize) -> Option<String> {
    let (_, class, value, own) = ICONS[i];
    let s = expand_env(&text(&icon_key(class), value));
    let plain = |s: &str| expand_env(s).trim_end_matches(",0").to_lowercase();
    (!s.is_empty() && plain(&s) != plain(own)).then_some(s)
}
/// (file, icon number)
fn split_icon(s: &str) -> (String, i32) {
    match s.rsplit_once(',').and_then(|(f, n)| Some((f, n.trim().parse().ok()?))) {
        Some((f, n)) => (f.trim().trim_matches('"').to_string(), n),
        None => (s.trim().trim_matches('"').to_string(), 0),
    }
}
/// The icon of one of `ICONS`, by its class and value: the one chosen for it, or Windows' own.
pub fn place_icon(class: &str, value: &str) -> Option<(String, i32)> {
    let i = ICONS.iter().position(|x| x.1.eq_ignore_ascii_case(class) && x.2 == value)?;
    let usable = |s: String| Some(split_icon(&s)).filter(|s| path_exists(&s.0));
    custom(i).and_then(usable).or_else(|| usable(expand_env(ICONS[i].3)))
}
/// The desktops read the icons again: ours and Explorer's.
pub fn icons_changed() {
    unsafe { SHChangeNotify(0x0800_0000 /*SHCNE_ASSOCCHANGED*/, 0, std::ptr::null(), std::ptr::null()) };
    announce(ICONS_CHANGED);
}
/// WM_SETTINGCHANGE's text for the above.
pub const ICONS_CHANGED: &str = "RustyExplorerDesktopIcons";
fn set_icon(i: usize, icon: &str) -> bool {
    let (_, class, value, _) = ICONS[i];
    let k = icon_key(class);
    reg_set_string(HKEY_CURRENT_USER, &k, value, icon) && (value.is_empty() || {
        // the bin's own default is what it shows now; Explorer swaps it as the bin fills
        let full = crate::vfs::recycle_count().0 > 0;
        (value == "full") != full || reg_set_string(HKEY_CURRENT_USER, &k, "", icon)
    })
}
pub fn apply_icons(i: &Ini, theme: &str) {
    if dword(THEMES, "ThemeChangesDesktopIcons", 1) == 0 {
        return;
    }
    let mut any = false;
    for (n, (_, class, value, _)) in ICONS.iter().enumerate() {
        let name = if value.is_empty() { "DefaultValue" } else { value };
        if let Some(v) = i.get(&format!("CLSID\\{class}\\DefaultIcon"), name) {
            let (f, at) = split_icon(v);
            any |= set_icon(n, &format!("{},{at}", theme_file(theme, &f)));
        }
    }
    if any {
        icons_changed();
    }
}
fn icons_text(name_file: &mut dyn FnMut(&str, &str) -> String) -> String {
    let mut s = String::new();
    let mut last = "";
    for (i, (_, class, value, own)) in ICONS.iter().enumerate() {
        let Some(v) = custom(i).or_else(|| (!own.is_empty()).then(|| own.to_string())) else { continue };
        if last != *class {
            s.push_str(&format!("{}[CLSID\\{class}\\DefaultIcon]\r\n", if s.is_empty() { "" } else { "\r\n" }));
            last = class;
        }
        let (f, at) = split_icon(&v);
        s.push_str(&format!("{}={},{at}\r\n", if value.is_empty() { "DefaultValue" } else { value }, name_file(tr!("Icons"), &f)));
    }
    s + "\r\n"
}
/// Windows' own dialog to choose an icon of a file.
fn pick_icon(hwnd: HWND, now: &str) -> Option<String> {
    let f = dynproc("shell32.dll", b"PickIconDlg\0")?;
    let (file, at) = split_icon(&expand_env(now));
    let mut buf = [0u16; 1024];
    for (d, c) in buf.iter_mut().take(1000).zip(file.encode_utf16()) {
        *d = c;
    }
    let mut n = at;
    let ok = unsafe {
        let f: unsafe extern "system" fn(HWND, *mut u16, u32, *mut i32) -> i32 = std::mem::transmute(f);
        f(hwnd, buf.as_mut_ptr(), buf.len() as u32, &mut n) == 1
    };
    ok.then(|| format!("{},{n}", expand_env(&from_wz(&buf))))
}
pub fn icon_settings() -> Vec<Row<'static>> {
    let mut v = vec![Row::para(tr!("Which of these are on the desktop. A change also applies to Windows' own desktop."))];
    // on = shown while there is no value: as Rusty Explorer's desktop has always been
    for (name, class, on) in [(tr!("Computer"), 0, true), ("User's Files", 1, false), (tr!("Network"), 2, false), (tr!("Recycle Bin"), 3, true), (tr!("Control Panel"), 5, false)].map(|(n, i, on)| (n, ICONS[i].1, on)) {
        v.push(Row::switch(name, "", move || dword(HIDE_ICONS, class, u32::from(!on)) == 0, move |on, h| {
            save(h, set_dword(HIDE_ICONS, class, u32::from(!on)));
            work(h, icons_changed);
        }).sub());
    }
    v.push(Row::button(tr!("Change an icon"), tr!("Choose a picture for one of them"), tr!("Choose"), |h| {
        let names: Vec<String> = ICONS.iter().map(|i| i.0.to_string()).collect();
        let c = cursor_pos();
        let Some(i) = choose(h, c.x, c.y, &names, None) else { return };
        let own = if ICONS[i].3.is_empty() { r"%SystemRoot%\System32\imageres.dll,0" } else { ICONS[i].3 };
        if let Some(s) = pick_icon(h, &custom(i).unwrap_or_else(|| own.into())) {
            work(h, move || {
                save(h, set_icon(i, &s));
                icons_changed();
            });
        }
    }).sub());
    if (0..ICONS.len()).any(|i| custom(i).is_some()) {
        v.push(Row::button(tr!("Restore default icons"), "", tr!("Restore"), |h| {
            if dialogs::confirm(h, tr!("Desktop icons"), tr!("Use Windows' own icons again?")) {
                work(h, move || {
                    for i in ICONS {
                        reg_delete_tree(HKEY_CURRENT_USER, &icon_key(i.1));
                    }
                    icons_changed();
                });
            }
        }).sub());
    }
    v.push(Row::reg(tr!("Allow themes to change desktop icons"), "", THEMES, "ThemeChangesDesktopIcons", 1, "").sub());
    v.push(Row::reg(tr!("Allow themes to change mouse pointers"), "", THEMES, "ThemeChangesMousePointers", 1, "").sub());
    v
}

// ------------------------------------------------------------------ saving
/// The look of now as a .theme file. `name_file` gets a folder and a path, and says how the theme
/// names that file.
fn theme_text(name: &str, slides: &str, name_file: &mut dyn FnMut(&str, &str) -> String) -> String {
    let get = |k: &str, v: &str| reg_get_string(HKEY_CURRENT_USER, k, v).unwrap_or_default();
    let mode = |v| if dword(PERSONALIZE, v, 1) != 0 { tr!("Light") } else { tr!("Dark") };
    let bg = background_color();
    let f = FITS[fit_index()];
    let mut s = format!("; Saved by Rusty Explorer\r\n\r\n[Theme]\r\nDisplayName={0}\r\n\r\n{1}[Control Panel\\Colors]\r\nBackground={2} {3} {4}\r\n\r\n[Control Panel\\Cursors]\r\n", name, icons_text(name_file), bg & 0xff, bg >> 8 & 0xff, bg >> 16 & 0xff);
    for c in ["AppStarting", "Arrow", "Crosshair", "Hand", "Help", "IBeam", "No", "NWPen", "SizeAll", "SizeNESW", "SizeNS", "SizeNWSE", "SizeWE", "UpArrow", "Wait"] {
        s.push_str(&format!("{c}={}\r\n", name_file(tr!("Cursors"), &get(r"Control Panel\Cursors", c))));
    }
    s.push_str(&format!("DefaultValue={}\r\n\r\n[Control Panel\\Desktop]\r\nWallpaper={}\r\nTileWallpaper={}\r\nWallpaperStyle={}\r\n\r\n", get(r"Control Panel\Cursors", ""), name_file("DesktopBackground", &wallpaper()), f.3, f.2));
    let w = wall();
    if w.slideshow {
        s.push_str(&format!("[Slideshow]\r\nInterval={}\r\nShuffle={}\r\nImagesRootPath={slides}\r\n\r\n", w.minutes * 60_000, w.shuffle as u8));
    }
    s.push_str(&sounds_text(name_file));
    s.push_str(&format!(
        "[VisualStyles]\r\nPath=%ResourceDir%\\Themes\\Aero\\Aero.msstyles\r\nColorStyle=NormalColor\r\nSize=NormalSize\r\nAutoColorization={}\r\nColorizationColor=0XC4{:06X}\r\nSystemMode={}\r\nAppMode={}\r\n\r\n[boot]\r\nSCRNSAVE.EXE={}\r\n\r\n[MasterThemeSelector]\r\nMTSM=RJSPBS\r\n",
        dword(DESKTOP, "AutoColorization", 0),
        swap(accent()),
        mode("SystemUsesLightTheme"),
        mode("AppsUseLightTheme"),
        get(DESKTOP, "SCRNSAVE.EXE")
    ));
    s
}
pub(super) fn utf16(s: &str) -> Vec<u8> {
    std::iter::once(0xfeffu16).chain(s.encode_utf16()).flat_map(|c| c.to_le_bytes()).collect()
}
pub fn save_theme(file: &str, name: &str) -> bool {
    // our own copies (picture of the day, a picture per display) are replaced later: keep one
    let ours = config::config_dir().to_lowercase() + "\\";
    let keep = split_ext(file).0.to_string();
    let s = theme_text(name, &wall().folder, &mut |_, p| {
        if !p.to_lowercase().starts_with(&ours) {
            return p.to_string();
        }
        let to = join_path(&keep, file_name(p));
        let ok = std::fs::create_dir_all(&keep).is_ok() && std::fs::copy(p, &to).is_ok();
        if ok { to } else { p.to_string() }
    });
    std::fs::create_dir_all(my_themes()).is_ok() && std::fs::write(file, utf16(&s)).is_ok()
}

/// The files of a pack: name in it, where it is now.
#[derive(Default)]
struct Files(Vec<(String, String)>);
impl Files {
    /// How the theme names `path`: files of Windows stay where every PC has them.
    fn add(&mut self, dir: &str, path: &str) -> String {
        let win = expand_env("%WINDIR%").to_lowercase() + "\\";
        if path.is_empty() || path.to_lowercase().starts_with(&win) || !path_exists(path) {
            return path.to_string();
        }
        if let Some(f) = self.0.iter().find(|f| same_path(&f.1, path)) {
            return f.0.clone();
        }
        let name = free_name(&self.0.iter().map(|f| f.0.clone()).collect::<Vec<_>>(), dir, file_name(path));
        self.0.push((name.clone(), path.to_string()));
        name
    }
}
/// Names differ in the whole pack, not only in their folder: some programs unpack it flat.
fn free_name(used: &[String], dir: &str, name: &str) -> String {
    let (stem, ext) = split_ext(name);
    (1..).map(|n| if n == 1 { format!("{stem}{ext}") } else { format!("{stem} ({n}){ext}") }).find(|n| !used.iter().any(|u| file_name(u).eq_ignore_ascii_case(n))).map(|n| format!("{dir}\\{n}")).unwrap_or_default()
}
/// The look of now as a .deskthemepack with everything it needs.
pub fn export(file: &str, name: &str) -> Result<(), String> {
    let mut files = Files::default();
    let w = wall();
    if w.slideshow {
        for p in pictures_in(&w.folder) {
            // also Windows' own: the slideshow shows one folder
            let n = free_name(&files.0.iter().map(|f| f.0.clone()).collect::<Vec<_>>(), "DesktopBackground", file_name(&p));
            files.0.push((n, p));
        }
    }
    let s = theme_text(name, "DesktopBackground", &mut |d, p| files.add(d, p));
    let size: u64 = files.0.iter().filter_map(|f| std::fs::metadata(&f.1).ok()).map(|m| m.len()).sum();
    if size > 1 << 30 {
        return Err(tr!("The pictures of this theme are too large for one file.").into());
    }
    let mut all = vec![(format!("{}.theme", safe_name(name)), utf16(&s))];
    for (n, p) in files.0 {
        all.push((n, std::fs::read(&p).map_err(|e| format!("{p}: {e}"))?));
    }
    let pack = cabinet(&all).ok_or(tr!("This theme has too many files."))?;
    std::fs::write(file, pack).map_err(|e| e.to_string())
}
pub fn safe_name(s: &str) -> String {
    s.replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_")
}

/// A cabinet of files, not compressed (pictures wouldn't get smaller). [MS-CAB]
fn cabinet(files: &[(String, Vec<u8>)]) -> Option<Vec<u8>> {
    const BLOCK: usize = 0x8000;
    let data: Vec<u8> = files.iter().flat_map(|f| f.1.iter().copied()).collect();
    let blocks = u16::try_from(data.len().div_ceil(BLOCK)).ok()?;
    let mut list = vec![];
    let mut at = 0u32;
    for (name, d) in files {
        let n = u32::try_from(d.len()).ok()?;
        list.extend(n.to_le_bytes());
        list.extend(at.to_le_bytes());
        // folder 0; 1 January 2024, 00:00; an ordinary file whose name is UTF-8
        for x in [0u16, (2024 - 1980) << 9 | 1 << 5 | 1, 0, 0x20 | 0x80] {
            list.extend(x.to_le_bytes());
        }
        list.extend(name.as_bytes());
        list.push(0);
        at = at.checked_add(n)?;
    }
    let first_file = 36 + 8;
    let first_data = first_file + list.len();
    let total = u32::try_from(first_data + data.len() + blocks as usize * 8).ok()?;
    let mut out = Vec::with_capacity(total as usize);
    out.extend(b"MSCF");
    for x in [0, total, 0, first_file as u32, 0] {
        out.extend(x.to_le_bytes());
    }
    out.extend([3, 1]);
    // one folder, the files, no flags, set 0, cabinet 0
    for x in [1, u16::try_from(files.len()).ok()?, 0, 0, 0] {
        out.extend(x.to_le_bytes());
    }
    out.extend((first_data as u32).to_le_bytes());
    out.extend(blocks.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out.extend(list);
    for b in data.chunks(BLOCK) {
        let n = (b.len() as u16).to_le_bytes();
        let sizes = [n[0], n[1], n[0], n[1]];
        out.extend(checksum(&sizes, checksum(b, 0)).to_le_bytes());
        out.extend(sizes);
        out.extend(b);
    }
    Some(out)
}
fn checksum(b: &[u8], seed: u32) -> u32 {
    let mut c = b.chunks_exact(4);
    let mut s = c.by_ref().fold(seed, |s, w| s ^ u32::from_le_bytes([w[0], w[1], w[2], w[3]]));
    // the bytes left over count from the highest
    s ^= c.remainder().iter().fold(0u32, |s, &x| s << 8 | x as u32);
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn theme_pack_opens_with_expand() {
        let dir = std::env::temp_dir().join(format!("re-theme-pack-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let files = vec![
            ("My th\u{e8}me.theme".to_string(), utf16("[Theme]\r\nDisplayName=x\r\n")),
            ("DesktopBackground\\a.jpg".to_string(), (0..100_003u32).map(|i| (i * 7 >> 3) as u8).collect::<Vec<u8>>()),
            ("Sounds\\b.wav".to_string(), vec![]),
            ("Sounds\\c.wav".to_string(), vec![1, 2, 3]),
        ];
        let cab = dir.join("t.deskthemepack");
        std::fs::write(&cab, cabinet(&files).unwrap()).unwrap();
        let out = dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let r = std::process::Command::new(expand_env("%WINDIR%\\System32\\expand.exe")).arg("-F:*").arg(&cab).arg(&out).output().unwrap();
        let bad: Vec<String> = files.iter().filter(|(n, d)| ![out.join(n), out.join(file_name(n))].iter().any(|p| std::fs::read(p).is_ok_and(|x| x == *d))).map(|f| f.0.clone()).collect();
        let said = String::from_utf8_lossy(&r.stdout).into_owned();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(bad.is_empty(), "{bad:?}\n{said}");
    }
    #[test]
    fn theme_parts() {
        assert_eq!(checksum(&[1, 0, 0, 0, 2, 3], 0), 1 ^ 0x0203);
        assert!(same_scheme("@mmres.dll,-800", r"@%SystemRoot%\System32\mmres.dll,-800") && !same_scheme("@mmres.dll,-801", "@mmres.dll,-800"));
        assert!(is_sound_section(r"appevents\schemes\apps\.default\systemhand\.current"));
        assert!(!is_sound_section(r"software\microsoft\windows\currentversion\run"));
        assert!(!is_sound_section(r"appevents\schemes\apps\.default\\.current"));
        assert_eq!(split_icon(r"C:\a,b.dll,-12"), (r"C:\a,b.dll".into(), -12));
        assert_eq!(split_icon(r"C:\a.ico"), (r"C:\a.ico".into(), 0));
        let used = vec!["Sounds\\a.wav".to_string()];
        assert_eq!(free_name(&used, "Cursors", "A.wav"), "Cursors\\A (2).wav");
    }
}
