//! Manifest and icons; see shared/build_app.rs.
include!("../../shared/build_app.rs");

fn main() {
    embed_icons("Focusrite plugin", &[(1, App::Dial), (2, App::DialLine)]);
}
