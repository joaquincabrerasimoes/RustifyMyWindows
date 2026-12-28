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

include!("../shared/icons.rs");

fn main() {
    println!("cargo:rerun-if-env-changed=RMW_PAYLOAD_DIR");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest_dir.parent().unwrap().to_path_buf();
    // (this file is also the build script of ../updater)
    for f in ["installer/build.rs", "shared/icons.rs", "installer/src/apps.rs"] {
        println!("cargo:rerun-if-changed={}", root.join(f).display());
    }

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
    fs::write(&res, app_res("Rustify My Windows", &[(1, App::Logo)])).unwrap();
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
    // ../updater: the same program without anything inside
    let only = env::var("CARGO_PKG_NAME").is_ok_and(|n| n == "rusty-updater");
    let mut code = format!("pub const MANAGER_ONLY: bool = {only};\n");
    let manager = match &override_dir {
        Some(d) => d.join("rusty-updater.exe"),
        None => root.join("updater/target/release/rusty-updater.exe"),
    };
    let mut data = "&[]".to_string();
    if !only {
        println!("cargo:rerun-if-changed={}", manager.display());
        let toml = root.join("updater/Cargo.toml");
        println!("cargo:rerun-if-changed={}", toml.display());
        let (theirs, ours) = (package_version(&toml).unwrap_or_default(), env::var("CARGO_PKG_VERSION").unwrap());
        assert!(theirs == ours, "updater/Cargo.toml has version {theirs} and installer/Cargo.toml {ours}: they must be the same");
        if manager.is_file() {
            data = format!("include_bytes!(r#\"{}\"#)", manager.display());
        } else {
            println!("cargo:warning=the updater is not built ({}): this whole installer will be copied instead. Run build.ps1.", manager.display());
        }
    }
    code += &format!("pub static MANAGER_EXE: &[u8] = {data};\npub static PAYLOADS: &[Payload] = &[\n");
    for app in APPS.iter().filter(|_| !only) {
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
