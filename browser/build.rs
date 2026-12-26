//! Compiles the browser's UI (ui/app.slint) and, for Kalpa, the C side of
//! the browser (src/wpe/kalpa-wpe.c) against WPE WebKit.
//!
//! KALPA_BROWSER_CHECK=1 skips the C side when WebKit is not installed, for
//! `cargo check` and `cargo test` on a development machine.

/// Names the blocking rules: what they are made from, so that a new list or
/// new code makes a new name (src/blocklist.rs).
fn blocklist_hash() {
    let mut h: u64 = 1469598103934665603;
    for f in ["lists/easylist.txt", "src/blocklist.rs", "src/easylist.rs"] {
        println!("cargo:rerun-if-changed={f}");
        for b in std::fs::read(f).expect(f) {
            h = (h ^ b as u64).wrapping_mul(1099511628211);
        }
    }
    println!("cargo:rustc-env=KALPA_BLOCKLIST_HASH={h:016x}");
}

fn main() {
    blocklist_hash();
    slint_build::compile("ui/app.slint").expect("compiling the Slint UI");
    println!("cargo:rerun-if-changed=ui");
    println!("cargo:rerun-if-changed=src/wpe");
    println!("cargo:rerun-if-env-changed=KALPA_BROWSER_CHECK");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        return;
    }

    let mut includes = Vec::new();
    for lib in ["wpe-webkit-2.0", "wpe-platform-2.0", "egl", "gbm", "xkbcommon", "glib-2.0"] {
        match pkg_config::Config::new().probe(lib) {
            Ok(l) => includes.extend(l.include_paths),
            Err(e) if std::env::var_os("KALPA_BROWSER_CHECK").is_some() => {
                println!("cargo:warning=skipping the WebKit glue: {lib}: {e}");
                return;
            }
            Err(e) => panic!("{lib}: {e}"),
        }
    }
    cc::Build::new()
        .file("src/wpe/kalpa-wpe.c")
        .includes(includes)
        .flag("-std=gnu11")
        .flag("-Wall")
        .flag("-Wextra")
        .flag("-Wno-unused-parameter")
        .compile("kalpa-wpe");
}
