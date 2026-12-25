//! Build script with zero build-dependencies.
//! * Embeds an application manifest (Per-Monitor-V2 DPI awareness, Common Controls v6, asInvoker).
//! * Generates a .res file containing the application icon (rasterised procedurally) and
//!   hands it straight to the MSVC linker, so no rc.exe / resource crates are required.

use std::env;
use std::fs;
use std::path::PathBuf;

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <assemblyIdentity type="win32" name="RustifyMyWindows.RustyTaskManager" version="0.1.0.0"/>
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

include!("../../shared/icons.rs");

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../shared/icons.rs");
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
    fs::write(&res, app_res("Rusty Task Manager", &[(1, App::Tasks)])).unwrap();
    println!("cargo:rustc-link-arg-bins={}", res.display());
    // GUI subsystem in release builds only, so debug builds keep a console for logs.
    if env::var("PROFILE").map(|p| p == "release").unwrap_or(false) {
        println!("cargo:rustc-link-arg-bins=/SUBSYSTEM:WINDOWS");
        println!("cargo:rustc-link-arg-bins=/ENTRY:mainCRTStartup");
    }
}
