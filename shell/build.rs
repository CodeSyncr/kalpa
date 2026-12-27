//! Generates `tokens.slint` (the `Tokens` global) from
//! design-system/tokens.json, then compiles ui/main.slint against it.

use std::path::PathBuf;

#[path = "design-system/gen.rs"]
mod gen;

fn main() {
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let src = std::fs::read_to_string("design-system/tokens.json").expect("design-system/tokens.json");
    std::fs::write(out.join("tokens.slint"), gen::tokens_slint(&src)).unwrap();
    println!("cargo:rerun-if-changed=design-system");
    println!("cargo:rerun-if-changed=ui");

    // The apps use a few standard widgets (list, text editor, scroll view);
    // the light Cupertino style is the closest to Kalpa's look (ADR-0035).
    let config = slint_build::CompilerConfiguration::new()
        .with_include_paths(vec![out.clone()])
        .with_style("cupertino-light".into());
    slint_build::compile_with_config("ui/main.slint", config).expect("compiling the Slint UI");
}
