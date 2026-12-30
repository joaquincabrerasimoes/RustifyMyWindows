//! Manifest and icons; see shared/build_app.rs.
include!("../../shared/build_app.rs");

fn main() {
    embed_icons("AULA plugin", &[(1, App::Keys), (2, App::KeysLine)]);
}
