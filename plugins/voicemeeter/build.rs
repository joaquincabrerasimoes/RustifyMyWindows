//! Manifest and icon; see shared/build_app.rs.
include!("../../shared/build_app.rs");

fn main() {
    embed_icons("Voicemeeter plugin", &[(1, App::Vm), (2, App::VmLine)]);
}
