//! Manifest and icons; see shared/build_app.rs.
include!("../../shared/build_app.rs");

fn main() {
    embed_icons("Battery Monitor plugin", &[(1, App::Battery), (2, App::BatteryLine)]);
}
