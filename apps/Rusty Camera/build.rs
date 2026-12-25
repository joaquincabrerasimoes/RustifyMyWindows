//! Manifest and icon; see shared/build_app.rs.
include!("../../shared/build_app.rs");

fn main() {
    embed("Rusty Camera");
    // loaded when first used: a stripped-down Windows may not have them, and the exe must start anyway
    for a in ["/DELAYLOAD:mfplat.dll", "/DELAYLOAD:mf.dll", "/DELAYLOAD:mfreadwrite.dll", "delayimp.lib"] {
        println!("cargo:rustc-link-arg-bins={a}");
    }
}

/// A white camera.
fn icon_pixel(u: f32, v: f32) -> [f32; 4] {
    let Some(bg) = tile(u, v) else { return [0.0; 4] };
    let white = [1.0, 1.0, 1.0, 1.0];
    let d = ((u - 0.5).powi(2) + (v - 0.54).powi(2)).sqrt();
    if d < 0.09 {
        return white;
    }
    if d < 0.16 {
        return [0.3, 0.12, 0.05, 1.0];
    }
    let body = (0.17..0.83).contains(&u) && (0.33..0.76).contains(&v);
    let hump = (0.37..0.63).contains(&u) && (0.24..0.34).contains(&v);
    if body || hump {
        return white;
    }
    bg
}
