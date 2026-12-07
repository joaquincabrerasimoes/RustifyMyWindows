//! Build script with zero build-dependencies.
//! * Embeds an application manifest (Per-Monitor-V2 DPI awareness, Common Controls v6, asInvoker).
//! * Generates a .res file containing the application icon (rasterised procedurally) and
//!   hands it straight to the MSVC linker, so no rc.exe / resource crates are required.

use std::env;
use std::fs;
use std::path::PathBuf;

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <assemblyIdentity type="win32" name="RustifyMyWindows.RustyTaskManager" version="1.0.0.0"/>
  <description>Rusty Task Manager</description>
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
    let target = env::var("TARGET").unwrap_or_default();
    if !target.contains("windows-msvc") {
        return;
    }
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());

    let man = out.join("rusty-taskmanager.manifest");
    fs::write(&man, MANIFEST).unwrap();
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", man.display());

    let res = out.join("rusty-taskmanager.res");
    fs::write(&res, build_res()).unwrap();
    println!("cargo:rustc-link-arg-bins={}", res.display());
    // GUI subsystem in release builds only, so debug builds keep a console for logs.
    if env::var("PROFILE").map(|p| p == "release").unwrap_or(false) {
        println!("cargo:rustc-link-arg-bins=/SUBSYSTEM:WINDOWS");
        println!("cargo:rustc-link-arg-bins=/ENTRY:mainCRTStartup");
    }
}

// ---------------------------------------------------------------------------------------------
// .res writer
// ---------------------------------------------------------------------------------------------

fn res_entry(buf: &mut Vec<u8>, ty: u16, name: u16, lang: u16, data: &[u8]) {
    let push32 = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    let push16 = |b: &mut Vec<u8>, v: u16| b.extend_from_slice(&v.to_le_bytes());
    push32(buf, data.len() as u32); // DataSize
    push32(buf, 32); // HeaderSize
    push16(buf, 0xFFFF);
    push16(buf, ty);
    push16(buf, 0xFFFF);
    push16(buf, name);
    push32(buf, 0); // DataVersion
    push16(buf, 0x1030); // MemoryFlags: MOVEABLE | PURE | DISCARDABLE
    push16(buf, lang);
    push32(buf, 0); // Version
    push32(buf, 0); // Characteristics
    buf.extend_from_slice(data);
    while buf.len() % 4 != 0 {
        buf.push(0);
    }
}

fn build_res() -> Vec<u8> {
    let mut buf = Vec::new();
    // Mandatory empty leading entry.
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
// Procedural icon: rounded tile with a gradient and a white activity graph.
// ---------------------------------------------------------------------------------------------

fn seg_dist(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    let (cx, cy) = (ax + t * dx - px, ay + t * dy - py);
    (cx * cx + cy * cy).sqrt()
}

fn icon_pixel(u: f32, v: f32) -> [f32; 4] {
    // u,v in [0,1]; returns premultiplied-free RGBA in [0,1]
    let r = 0.22;
    let (cx, cy) = (u.clamp(r, 1.0 - r), v.clamp(r, 1.0 - r));
    let inside = ((u - cx).powi(2) + (v - cy).powi(2)).sqrt() <= r && u >= 0.02 && u <= 0.98 && v >= 0.02 && v <= 0.98;
    let inside = inside || (u >= 0.02 && u <= 0.98 && v >= 0.02 && v <= 0.98 && (u >= r && u <= 1.0 - r || v >= r && v <= 1.0 - r));
    if !inside {
        return [0.0; 4];
    }
    // background gradient: deep blue -> cyan
    let t = (u * 0.4 + v * 0.6).clamp(0.0, 1.0);
    let mut col = [
        0.02 + 0.10 * (1.0 - t),
        0.36 + 0.35 * (1.0 - t),
        0.75 + 0.20 * (1.0 - t),
    ];
    // graph polyline
    let pts = [(0.14, 0.66), (0.32, 0.66), (0.42, 0.34), (0.54, 0.80), (0.64, 0.50), (0.72, 0.58), (0.86, 0.58)];
    let mut d = f32::MAX;
    for w in pts.windows(2) {
        d = d.min(seg_dist(u, v, w[0].0, w[0].1, w[1].0, w[1].1));
    }
    // area under graph (light)
    let mut yline = None;
    for w in pts.windows(2) {
        if u >= w[0].0 && u <= w[1].0 {
            let k = (u - w[0].0) / (w[1].0 - w[0].0);
            yline = Some(w[0].1 + k * (w[1].1 - w[0].1));
        }
    }
    if let Some(y) = yline {
        if v > y && v < 0.86 {
            for c in col.iter_mut() {
                *c = *c * 0.75 + 0.25;
            }
        }
    }
    let stroke = 0.055;
    if d < stroke {
        let a = ((stroke - d) / 0.02).clamp(0.0, 1.0);
        for c in col.iter_mut() {
            *c = *c * (1.0 - a) + a;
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
            let cnt = (ss * ss) as f32;
            let a = acc[3] / cnt;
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
    w32(&mut out, 0);
    w32(&mut out, 0);
    w32(&mut out, 0);
    w32(&mut out, 0);
    w32(&mut out, 0);
    w32(&mut out, 0);
    for y in (0..n).rev() {
        for x in 0..n {
            out.extend_from_slice(&px[y * n + x]);
        }
    }
    let row_bytes = ((n + 31) / 32) * 4;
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
