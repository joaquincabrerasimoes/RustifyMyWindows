//! Manifest and icon; see shared/build_app.rs.
include!("../../shared/build_app.rs");

fn main() {
    embed("Rusty Calculator");
}

/// A display and a 3 x 3 keypad.
fn icon_pixel(u: f32, v: f32) -> [f32; 4] {
    let Some(bg) = tile(u, v) else { return [0.0; 4] };
    if (0.2..0.8).contains(&u) && (0.17..0.35).contains(&v) {
        return [1.0, 0.95, 0.88, 1.0];
    }
    for row in 0..3 {
        for col in 0..3 {
            let (x, y) = (0.2 + col as f32 * 0.22, 0.43 + row as f32 * 0.14);
            if u >= x && u < x + 0.16 && v >= y && v < y + 0.1 {
                return if col == 2 { [0.25, 0.1, 0.04, 1.0] } else { [1.0, 1.0, 1.0, 1.0] };
            }
        }
    }
    bg
}
