//! Manifest and icon; see shared/build_app.rs.
include!("../../shared/build_app.rs");

fn main() {
    embed("Rusty Photos", App::Photos);
    // loaded when first used: a stripped-down Windows may not have it, and the exe must start anyway
    for a in ["/DELAYLOAD:mfplat.dll", "delayimp.lib"] {
        println!("cargo:rustc-link-arg-bins={a}");
    }
}
