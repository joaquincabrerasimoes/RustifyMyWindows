// Build script of the small apps, included by their build.rs, which defines
// icon_pixel(u, v) -> [f32; 4] (the icon, drawn over 0..1) and calls embed("<Name>"): links the
// manifest and a .res with the icon, without rc.exe.

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <assemblyIdentity type="win32" name="RustifyMyWindows.@NAME@" version="0.1.0.0"/>
  <description>@NAME@</description>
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

fn embed(name: &str) {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../shared/build_app.rs");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let man = out.join("app.manifest");
    std::fs::write(&man, MANIFEST.replace("@NAME@", &name.replace(' ', ""))).unwrap();
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", man.display());
    let res = out.join("app.res");
    std::fs::write(&res, build_res()).unwrap();
    println!("cargo:rustc-link-arg-bins={}", res.display());
}

/// The rust-orange rounded tile the icons are drawn on; None outside it.
fn tile(u: f32, v: f32) -> Option<[f32; 4]> {
    let r = 0.2;
    let (cx, cy) = (u.clamp(0.04 + r, 0.96 - r), v.clamp(0.04 + r, 0.96 - r));
    if (u - cx).powi(2) + (v - cy).powi(2) > r * r {
        return None;
    }
    let t = (u + v) * 0.5;
    Some([0.93 - 0.22 * t, 0.45 - 0.25 * t, 0.12 - 0.04 * t, 1.0])
}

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
