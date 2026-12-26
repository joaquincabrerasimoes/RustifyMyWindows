//! The icon, name and version of the DLL; see shared/icons.rs.
include!("../../shared/icons.rs");

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../shared/icons.rs");
    std::env::set_var("RES_DLL", "1"); // for the file name in its version
    let res = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("plugin.res");
    std::fs::write(&res, app_res("OneDrive plugin", &[(1, App::OneDrive)])).unwrap();
    println!("cargo:rustc-cdylib-link-arg={}", res.display());
}
