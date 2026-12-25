//! Manifest and icon; see shared/build_app.rs.
include!("../../shared/build_app.rs");

fn main() {
    embed("Rusty Camera", App::Camera);
    // loaded when first used: a stripped-down Windows may not have them, and the exe must start anyway
    for a in ["/DELAYLOAD:mfplat.dll", "/DELAYLOAD:mf.dll", "/DELAYLOAD:mfreadwrite.dll", "delayimp.lib"] {
        println!("cargo:rustc-link-arg-bins={a}");
    }
}
