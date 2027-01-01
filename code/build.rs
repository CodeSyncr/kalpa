//! Gives the Windows program its icon, version and manifest, which `pc/inside.sh` has made.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=KALPA_RESOURCES");
    if let Ok(f) = std::env::var("KALPA_RESOURCES") { println!("cargo:rustc-link-arg-bins={f}\ncargo:rerun-if-changed={f}"); }
}
