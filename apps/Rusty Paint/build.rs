//! Manifest and icon; see shared/build_app.rs.
include!("../../shared/build_app.rs");

fn main() {
    embed("Rusty Paint");
}

/// A white painter's palette with four colours.
fn icon_pixel(u: f32, v: f32) -> [f32; 4] {
    let Some(bg) = tile(u, v) else { return [0.0; 4] };
    let dist = |x: f32, y: f32| ((u - x).powi(2) + (v - y).powi(2)).sqrt();
    for (x, y, c) in [
        (0.34, 0.42, [0.85, 0.16, 0.16, 1.0]),
        (0.50, 0.31, [0.96, 0.75, 0.10, 1.0]),
        (0.67, 0.40, [0.16, 0.62, 0.28, 1.0]),
        (0.33, 0.61, [0.15, 0.42, 0.86, 1.0]),
    ] {
        if dist(x, y) < 0.072 {
            return c;
        }
    }
    let hole = dist(0.60, 0.66) < 0.085;
    let body = ((u - 0.5) / 0.36).powi(2) + ((v - 0.5) / 0.32).powi(2) < 1.0;
    if body && !hole {
        return [1.0, 1.0, 1.0, 1.0];
    }
    bg
}
