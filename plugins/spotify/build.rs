//! Manifest and icons; see shared/build_app.rs.
include!("../../shared/build_app.rs");

fn main() {
    embed_icons("Spotify plugin", &[(1, App::Music), (2, App::MusicLine)]);
}
