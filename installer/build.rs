//! Build script with zero build-dependencies.
//! * Embeds the application manifest (asInvoker: the installer elevates only the steps that need
//!   it, so per-user settings land in the signed-in user's registry).
//! * Writes a .res with a procedurally drawn icon, linked directly (no rc.exe).
//! * Embeds every app's release build (apps/<name>/target/release/<exe>) as the install payload.
//!   RMW_PAYLOAD_DIR=<folder> takes the executables from one folder instead.
//! * Embeds the official plugins of each app (plugins/<id>/plugin.ini and its built entry file,
//!   or <RMW_PAYLOAD_DIR>\plugins\<id>\).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

include!("src/apps.rs");

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <assemblyIdentity type="win32" name="RustifyMyWindows.Installer" version="0.1.0.0"/>
  <description>Rustify My Windows</description>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0"
        processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <asmv3:application>
    <asmv3:windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </asmv3:windowsSettings>
  </asmv3:application>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
</assembly>
"#;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/apps.rs");
    println!("cargo:rerun-if-env-changed=RMW_PAYLOAD_DIR");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest_dir.parent().unwrap().to_path_buf();

    write_payload(&root, &out);

    if !env::var("TARGET").unwrap_or_default().contains("windows-msvc") {
        return;
    }
    let man = out.join("rustify-my-windows.manifest");
    fs::write(&man, MANIFEST).unwrap();
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", man.display());
    // loaded when first used: a stripped-down Windows may not have it, and the exe must start anyway
    for a in ["/DELAYLOAD:srclient.dll", "delayimp.lib"] {
        println!("cargo:rustc-link-arg-bins={a}");
    }
    let res = out.join("rustify-my-windows.res");
    fs::write(&res, build_res()).unwrap();
    println!("cargo:rustc-link-arg-bins={}", res.display());
    // GUI subsystem in release builds; the CLI attaches to the parent console when there is one.
    if env::var("PROFILE").map(|p| p == "release").unwrap_or(false) {
        println!("cargo:rustc-link-arg-bins=/SUBSYSTEM:WINDOWS");
        println!("cargo:rustc-link-arg-bins=/ENTRY:mainCRTStartup");
    }
}

/// `version = "..."` from the [package] section of a Cargo.toml.
fn package_version(toml: &Path) -> Option<String> {
    let text = fs::read_to_string(toml).ok()?;
    let mut in_package = false;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_package = l == "[package]";
        } else if in_package && l.starts_with("version") {
            let v = l.split_once('=')?.1.trim().trim_matches('"');
            return Some(v.to_string());
        }
    }
    None
}

fn write_payload(root: &Path, out: &Path) {
    let override_dir = env::var_os("RMW_PAYLOAD_DIR").map(PathBuf::from);
    let mut code = String::from("pub static PAYLOADS: &[Payload] = &[\n");
    for app in APPS {
        let src = root.join(app.source);
        let exe = match &override_dir {
            Some(d) => d.join(app.exe),
            None => src.join("target").join("release").join(app.exe),
        };
        let toml = src.join("Cargo.toml");
        println!("cargo:rerun-if-changed={}", exe.display());
        println!("cargo:rerun-if-changed={}", toml.display());
        let version = package_version(&toml).unwrap_or_default();
        let pdb = exe.with_file_name(format!("{}.pdb", app.exe.trim_end_matches(".exe").replace('-', "_")));
        println!("cargo:rerun-if-changed={}", pdb.display());
        let symbols = if exe.is_file() && pdb.is_file() { format!("include_bytes!(r#\"{}\"#)", pdb.display()) } else { "&[]".to_string() };
        let data = if exe.is_file() {
            format!("include_bytes!(r#\"{}\"#)", exe.display())
        } else {
            println!("cargo:warning={} is not built ({}): the installer will not include it. Run build.ps1 to build every app first.", app.name, exe.display());
            "&[]".to_string()
        };
        let mut extras = String::new();
        for pid in app.plugins {
            for (rel, file) in plugin_files(root, override_dir.as_deref(), pid) {
                println!("cargo:rerun-if-changed={}", file.display());
                if file.is_file() {
                    extras += &format!("(r#\"{}\"#, include_bytes!(r#\"{}\"#)), ", rel, file.display());
                } else {
                    println!("cargo:warning=plugin {} is not built ({}): the installer will not include it. Run build.ps1.", pid, file.display());
                }
            }
        }
        code += &format!("    Payload {{ id: {:?}, version: {:?}, data: {}, symbols: {}, extras: &[{}] }},\n", app.id, version, data, symbols, extras);
    }
    code += "];\n";
    fs::write(out.join("payload.rs"), code).unwrap();
}

/// (path under the app's install folder, file to embed) of one plugin: its plugin.ini and the
/// `entry=` file it names.
fn plugin_files(root: &Path, override_dir: Option<&Path>, id: &str) -> Vec<(String, PathBuf)> {
    let src = root.join("plugins").join(id);
    let ini = src.join("plugin.ini");
    println!("cargo:rerun-if-changed={}", ini.display());
    let entry = fs::read_to_string(&ini)
        .ok()
        .and_then(|t| t.lines().find_map(|l| l.trim().strip_prefix("entry=").map(|e| e.trim().to_string())))
        .unwrap_or_default();
    if entry.is_empty() {
        println!("cargo:warning=plugins/{}/plugin.ini has no entry=", id);
        return vec![];
    }
    let built = match override_dir {
        Some(d) => d.join("plugins").join(id).join(&entry),
        None => src.join("target").join("release").join(&entry),
    };
    vec![(format!(r"plugins\{}\plugin.ini", id), ini), (format!(r"plugins\{}\{}", id, entry), built)]
}

// ---------------------------------------------------------------------------------------------
// .res writer (same layout as Rusty Task Manager's)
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
    let mut group = Vec::new();
    group.extend_from_slice(&0u16.to_le_bytes());
    group.extend_from_slice(&1u16.to_le_bytes());
    group.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    for (i, &s) in sizes.iter().enumerate() {
        let dib = icon_dib(s);
        let id = (i + 1) as u16;
        res_entry(&mut buf, 3, id, 0x0409, &dib);
        let wb = if s >= 256 { 0u8 } else { s as u8 };
        group.extend_from_slice(&[wb, wb, 0, 0]);
        group.extend_from_slice(&1u16.to_le_bytes());
        group.extend_from_slice(&32u16.to_le_bytes());
        group.extend_from_slice(&(dib.len() as u32).to_le_bytes());
        group.extend_from_slice(&id.to_le_bytes());
    }
    res_entry(&mut buf, 14, 1, 0x0409, &group);
    buf
}

// ---------------------------------------------------------------------------------------------
// Procedural icon: rounded rust-orange tile with a white gear.
// ---------------------------------------------------------------------------------------------

fn icon_pixel(u: f32, v: f32) -> [f32; 4] {
    let r = 0.22;
    let inner = (0.02..=0.98).contains(&u) && (0.02..=0.98).contains(&v);
    let (cx, cy) = (u.clamp(r, 1.0 - r), v.clamp(r, 1.0 - r));
    if !inner || ((u - cx).powi(2) + (v - cy).powi(2)).sqrt() > r && !(u >= r && u <= 1.0 - r || v >= r && v <= 1.0 - r) {
        return [0.0; 4];
    }
    // rust orange -> deep red
    let t = (u * 0.5 + v * 0.5).clamp(0.0, 1.0);
    let mut col = [0.93 - 0.22 * t, 0.45 - 0.25 * t, 0.12 - 0.04 * t];
    // gear: 8 teeth around a ring
    let (dx, dy) = (u - 0.5, v - 0.5);
    let d = (dx * dx + dy * dy).sqrt();
    let a = dy.atan2(dx);
    let tooth = ((a * 8.0 / 2.0).sin().abs() > 0.55) as i32 as f32;
    let outer = 0.27 + 0.07 * tooth;
    if d < outer && d > 0.12 {
        let edge = ((outer - d).min(d - 0.12) / 0.012).clamp(0.0, 1.0);
        for c in col.iter_mut() {
            *c = *c * (1.0 - edge) + edge;
        }
    }
    [col[0], col[1], col[2], 1.0]
}

fn icon_dib(size: u32) -> Vec<u8> {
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
                    let p = icon_pixel(u, v);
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
