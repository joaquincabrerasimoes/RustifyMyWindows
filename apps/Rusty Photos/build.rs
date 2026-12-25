//! Manifest and icon; see shared/build_app.rs.
include!("../../shared/build_app.rs");

fn main() {
    embed("Rusty Photos");
    // loaded when first used: a stripped-down Windows may not have it, and the exe must start anyway
    for a in ["/DELAYLOAD:mfplat.dll", "delayimp.lib"] {
        println!("cargo:rustc-link-arg-bins={a}");
    }
}

/// A white picture frame with a sun and two hills.
fn icon_pixel(u: f32, v: f32) -> [f32; 4] {
    let Some(bg) = tile(u, v) else { return [0.0; 4] };
    let white = [1.0, 1.0, 1.0, 1.0];
    if !((0.17..0.83).contains(&u) && (0.23..0.77).contains(&v)) {
        return bg;
    }
    if !((0.23..0.77).contains(&u) && (0.29..0.71).contains(&v)) {
        return white;
    }
    let sun = (u - 0.62).powi(2) + (v - 0.41).powi(2) < 0.055 * 0.055;
    let hill = |x: f32, top: f32| v > top + (u - x).abs() * 1.05;
    if sun || hill(0.4, 0.43) || hill(0.63, 0.55) {
        white
    } else {
        bg
    }
}
