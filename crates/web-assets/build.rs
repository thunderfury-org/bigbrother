use std::path::PathBuf;

fn main() {
    let manifest_dir =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR unset"));
    let dist = manifest_dir.join("../../web/dist");
    if let Err(err) = std::fs::create_dir_all(&dist) {
        panic!("failed to create {}: {err}", dist.display());
    }
    println!("cargo:rerun-if-changed=../../web/dist");
}
