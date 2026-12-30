//! Manifest and icons; see shared/build_app.rs.
include!("../../shared/build_app.rs");

fn main() {
    embed_icons("Logitech plugin", &[(1, App::Mouse), (2, App::MouseLine)]);
}
