//! Manifest and icons; see shared/build_app.rs.
include!("../../shared/build_app.rs");

fn main() {
    embed_icons("Widgets plugin", &[(1, App::Widgets), (2, App::WidgetsLine)]);
}
