// Build script of the small apps, included by their build.rs, which calls embed("<Name>", <icon>):
// links the manifest and a .res with the icon (see icons.rs), without rc.exe.

include!("icons.rs");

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

#[allow(dead_code)]
fn embed(name: &str, icon: App) {
    embed_icons(name, &[(1, icon)]);
}
/// Several icons, each under its resource id; the first is the program's.
fn embed_icons(name: &str, icons: &[(u16, App)]) {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../shared/build_app.rs");
    println!("cargo:rerun-if-changed=../../shared/icons.rs");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let man = out.join("app.manifest");
    std::fs::write(&man, MANIFEST.replace("@NAME@", &name.replace(' ', ""))).unwrap();
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", man.display());
    let res = out.join("app.res");
    std::fs::write(&res, app_res(name, icons)).unwrap();
    println!("cargo:rustc-link-arg-bins={}", res.display());
}
