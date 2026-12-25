fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let manifest = std::path::Path::new(&dir).join("app.manifest");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=build.rs");
    // Embed the application manifest (common controls v6, per-monitor DPI v2,
    // long path awareness, segment heap) with the MSVC linker.
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
    // loaded when first used: a stripped-down Windows may not have them, and the exe must start anyway
    for a in ["/DELAYLOAD:mfplat.dll", "/DELAYLOAD:mfreadwrite.dll", "delayimp.lib"] {
        println!("cargo:rustc-link-arg-bins={a}");
    }
    build_identity(&dir);
    file_dialog_dlls(&dir);
    // the app's icons, drawn here and linked as a .res (no rc.exe): 1 = Rusty Explorer (a
    // folder), 2 = Control Panel, 3 = Rusty Snipping Tool. See util::set_window_icon.
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let res = out.join("rusty-explorer.res");
    std::fs::write(&res, build_res()).unwrap();
    println!("cargo:rustc-link-arg-bins={}", res.display());
}

/// The file dialog DLLs (filedialog/, built first by build.ps1 and CI) are embedded when they
/// exist: cfg re_fd64 / re_fd32 and their paths in RE_FD64 / RE_FD32 (see src/filedialog.rs).
fn file_dialog_dlls(dir: &str) {
    println!("cargo:rustc-check-cfg=cfg(re_fd64)");
    println!("cargo:rustc-check-cfg=cfg(re_fd32)");
    let base = std::path::Path::new(dir).join("filedialog").join("target");
    for (cfg, env, sub) in [("re_fd64", "RE_FD64", "x86_64-pc-windows-msvc"), ("re_fd32", "RE_FD32", "i686-pc-windows-msvc")] {
        let p = base.join(sub).join("release").join("rusty_filedialog.dll");
        println!("cargo:rerun-if-changed={}", p.display());
        if p.is_file() {
            println!("cargo:rustc-cfg={cfg}");
            println!("cargo:rustc-env={env}={}", p.display());
        } else {
            println!("cargo:warning=no {} file dialog DLL at {} (build filedialog/ first; build.ps1 does)", if cfg == "re_fd64" { "64-bit" } else { "32-bit" }, p.display());
        }
    }
}

/// RE_GIT (short commit, "-dirty" with uncommitted changes) and RE_BUILD_DATE, shown in the
/// log header so a log from another machine says exactly which build wrote it.
fn build_identity(dir: &str) {
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    if let Some(hash) = git(&["rev-parse", "--short", "HEAD"]) {
        let dirty = git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty());
        println!("cargo:rustc-env=RE_GIT={hash}{}", if dirty { "-dirty" } else { "" });
        // a commit or checkout changes these
        for p in ["HEAD", "logs/HEAD"] {
            if let Some(f) = git(&["rev-parse", "--path-format=absolute", "--git-path", p]) {
                println!("cargo:rerun-if-changed={f}");
            }
        }
    }
    println!("cargo:rerun-if-changed=src");
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (y, m, d) = civil(secs as i64 / 86400);
    println!("cargo:rustc-env=RE_BUILD_DATE={y:04}-{m:02}-{d:02}");
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian.
fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

// ---------------------------------------------------------------------------------------------
// Icons: .res writer (the layout of the installer's and Rusty Task Manager's) and the drawings
// ---------------------------------------------------------------------------------------------

fn res_entry(buf: &mut Vec<u8>, ty: u16, name: u16, lang: u16, data: &[u8]) {
    let push32 = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    let push16 = |b: &mut Vec<u8>, v: u16| b.extend_from_slice(&v.to_le_bytes());
    push32(buf, data.len() as u32);
    push32(buf, 32);
    push16(buf, 0xFFFF);
    push16(buf, ty);
    push16(buf, 0xFFFF);
    push16(buf, name);
    push32(buf, 0);
    push16(buf, 0x1030);
    push16(buf, lang);
    push32(buf, 0);
    push32(buf, 0);
    buf.extend_from_slice(data);
    while !buf.len().is_multiple_of(4) {
        buf.push(0);
    }
}

fn build_res() -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(&[0, 0, 0, 0, 0x20, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0]);
    buf.extend_from_slice(&[0u8; 16]);
    let sizes = [16u32, 20, 24, 32, 40, 48, 64, 256];
    let drawings: [(u16, fn(f32, f32) -> [f32; 4]); 3] = [(1, folder_pixel), (2, control_panel_pixel), (3, snip_pixel)];
    for (group_id, draw) in drawings {
        let mut group = Vec::new();
        group.extend_from_slice(&0u16.to_le_bytes());
        group.extend_from_slice(&1u16.to_le_bytes());
        group.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
        for (i, &s) in sizes.iter().enumerate() {
            let dib = icon_dib(s, draw);
            let id = group_id * 100 + i as u16;
            res_entry(&mut buf, 3, id, 0x0409, &dib);
            let wb = if s >= 256 { 0u8 } else { s as u8 };
            group.extend_from_slice(&[wb, wb, 0, 0]);
            group.extend_from_slice(&1u16.to_le_bytes());
            group.extend_from_slice(&32u16.to_le_bytes());
            group.extend_from_slice(&(dib.len() as u32).to_le_bytes());
            group.extend_from_slice(&id.to_le_bytes());
        }
        res_entry(&mut buf, 14, group_id, 0x0409, &group);
    }
    buf
}

/// Inside a rounded rectangle.
fn rrect(u: f32, v: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> bool {
    if u < x0 || u > x1 || v < y0 || v > y1 {
        return false;
    }
    let cx = u.clamp(x0 + r, x1 - r);
    let cy = v.clamp(y0 + r, y1 - r);
    (u - cx).powi(2) + (v - cy).powi(2) <= r * r
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// Rusty Explorer: a rust-orange folder with a sheet of paper in it.
fn folder_pixel(u: f32, v: f32) -> [f32; 4] {
    let back = [0.66, 0.24, 0.07];
    // front panel, lit from the top
    if rrect(u, v, 0.04, 0.36, 0.96, 0.88, 0.08) {
        let t = ((v - 0.36) / 0.52).clamp(0.0, 1.0);
        let mut c = mix([0.98, 0.58, 0.22], [0.82, 0.33, 0.09], t);
        if v < 0.385 {
            c = mix(c, [1.0, 0.85, 0.65], 0.55);
        }
        return [c[0], c[1], c[2], 1.0];
    }
    // the sheet sticking out
    if rrect(u, v, 0.15, 0.24, 0.85, 0.5, 0.03) {
        let line = (v > 0.29 && v < 0.315 && u > 0.22 && u < 0.7) as i32 as f32;
        let c = mix([0.98, 0.97, 0.95], [0.85, 0.82, 0.78], line);
        return [c[0], c[1], c[2], 1.0];
    }
    // back panel and its tab
    if rrect(u, v, 0.06, 0.2, 0.94, 0.86, 0.07) || rrect(u, v, 0.06, 0.12, 0.44, 0.3, 0.05) {
        return [back[0], back[1], back[2], 1.0];
    }
    [0.0; 4]
}

/// Control Panel: a slate tile with three sliders and rust-orange knobs.
fn control_panel_pixel(u: f32, v: f32) -> [f32; 4] {
    if !rrect(u, v, 0.04, 0.04, 0.96, 0.96, 0.2) {
        return [0.0; 4];
    }
    let t = ((u + v) * 0.5).clamp(0.0, 1.0);
    let mut c = mix([0.27, 0.32, 0.40], [0.15, 0.18, 0.24], t);
    for (row, knob) in [(0.3f32, 0.36f32), (0.5, 0.64), (0.7, 0.46)] {
        if rrect(u, v, 0.2, row - 0.028, 0.8, row + 0.028, 0.028) {
            c = [0.82, 0.85, 0.9];
        }
        let d = ((u - knob).powi(2) + (v - row).powi(2)).sqrt();
        if d < 0.095 {
            c = if d > 0.07 { [1.0, 1.0, 1.0] } else { mix([0.98, 0.52, 0.2], [0.85, 0.34, 0.1], ((v - row + 0.07) / 0.14).clamp(0.0, 1.0)) };
        }
    }
    [c[0], c[1], c[2], 1.0]
}

/// Rusty Snipping Tool: the corners of a selection with a red stroke drawn in it.
fn snip_pixel(u: f32, v: f32) -> [f32; 4] {
    if !rrect(u, v, 0.05, 0.05, 0.95, 0.95, 0.2) {
        return [0.0; 4];
    }
    let mut c = mix([0.98, 0.56, 0.24], [0.8, 0.3, 0.08], v);
    if rrect(u, v, 0.2, 0.2, 0.8, 0.8, 0.07) {
        c = [1.0, 0.98, 0.95];
        // the frame is left out in the middle of each side
        let corner = (u - 0.5).abs() > 0.12 && (v - 0.5).abs() > 0.12;
        if corner && !rrect(u, v, 0.285, 0.285, 0.715, 0.715, 0.02) {
            c = [0.24, 0.26, 0.32];
        }
        let wave = 0.5 + 0.09 * ((u - 0.36) * 22.0).sin();
        if (0.36..0.64).contains(&u) && (v - wave).abs() < 0.05 {
            c = [0.88, 0.14, 0.12];
        }
    }
    [c[0], c[1], c[2], 1.0]
}

fn icon_dib(size: u32, draw: fn(f32, f32) -> [f32; 4]) -> Vec<u8> {
    let n = size as usize;
    let ss = 4usize;
    let mut px = vec![[0u8; 4]; n * n];
    for y in 0..n {
        for x in 0..n {
            let mut acc = [0f32; 4];
            for sy in 0..ss {
                for sx in 0..ss {
                    let u = (x as f32 + (sx as f32 + 0.5) / ss as f32) / n as f32;
                    let v = (y as f32 + (sy as f32 + 0.5) / ss as f32) / n as f32;
                    let p = draw(u, v);
                    for c in 0..3 {
                        acc[c] += p[c] * p[3];
                    }
                    acc[3] += p[3];
                }
            }
            let a = acc[3] / (ss * ss) as f32;
            let (r, g, b) = if a > 0.0 { (acc[0] / acc[3], acc[1] / acc[3], acc[2] / acc[3]) } else { (0.0, 0.0, 0.0) };
            px[y * n + x] = [(b * 255.0) as u8, (g * 255.0) as u8, (r * 255.0) as u8, (a * 255.0).round() as u8];
        }
    }
    let mut out = Vec::new();
    let w32 = |o: &mut Vec<u8>, v: u32| o.extend_from_slice(&v.to_le_bytes());
    w32(&mut out, 40);
    w32(&mut out, size);
    w32(&mut out, size * 2);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    for _ in 0..6 {
        w32(&mut out, 0);
    }
    for y in (0..n).rev() {
        for x in 0..n {
            out.extend_from_slice(&px[y * n + x]);
        }
    }
    let row_bytes = n.div_ceil(32) * 4;
    for y in (0..n).rev() {
        let mut row = vec![0u8; row_bytes];
        for x in 0..n {
            if px[y * n + x][3] == 0 {
                row[x / 8] |= 0x80 >> (x % 8);
            }
        }
        out.extend_from_slice(&row);
    }
    out
}
