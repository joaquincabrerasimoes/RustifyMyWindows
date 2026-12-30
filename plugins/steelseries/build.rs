//! Manifest and icons; see shared/build_app.rs.
include!("../../shared/build_app.rs");

fn main() {
    embed_icons("SteelSeries plugin", &[(1, App::Headset), (2, App::HeadsetLine)]);
}
