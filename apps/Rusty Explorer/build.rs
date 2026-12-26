include!("../../shared/icons.rs");

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let manifest = std::path::Path::new(&dir).join("app.manifest");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../shared/icons.rs");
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
    // the app's icons, drawn here and linked as a .res (no rc.exe): 1 = Rusty Explorer,
    // 2 = Control Panel, 3 = Rusty Snipping Tool, 4 = Calendar. See util::set_window_icon.
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let res = out.join("rusty-explorer.res");
    std::fs::write(&res, app_res("Rusty Explorer", &[(1, App::Explorer), (2, App::ControlPanel), (3, App::Snip), (4, App::Calendar)])).unwrap();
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
