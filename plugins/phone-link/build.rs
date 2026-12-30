//! Manifest and icon; see shared/build_app.rs.
include!("../../shared/build_app.rs");

fn main() {
    embed_icons("Phone Link plugin", &[(1, App::Phone), (2, App::PhoneLine)]);
}
