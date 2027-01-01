//! Manifest and icon; see shared/build_app.rs.
include!("../../shared/build_app.rs");

fn main() {
    embed("Rusty Shell", App::Explorer);
}
