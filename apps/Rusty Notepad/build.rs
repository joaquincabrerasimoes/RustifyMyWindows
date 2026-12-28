//! Manifest and icon; see shared/build_app.rs.
include!("../../shared/build_app.rs");

fn main() {
    embed("Rusty Notepad", App::Notepad);
    // loaded when first used (dialogs, printing, dropped files): the window opens faster without them
    for a in ["/DELAYLOAD:comdlg32.dll", "/DELAYLOAD:shell32.dll", "/DELAYLOAD:ole32.dll", "delayimp.lib"] {
        println!("cargo:rustc-link-arg-bins={a}");
    }
}
