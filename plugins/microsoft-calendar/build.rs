//! Manifest and icon; see shared/build_app.rs.
include!("../../shared/build_app.rs");

fn main() {
    embed("Microsoft Calendar plugin", App::CalendarPanes);
}
