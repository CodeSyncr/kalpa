//! Compiles the shell's own ui/main.slint, with the same tokens and style as
//! shell/build.rs.

use std::path::PathBuf;

#[path = "../../shell/design-system/gen.rs"]
mod gen;

fn main() {
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let src = std::fs::read_to_string("../../shell/design-system/tokens.json").expect("shell/design-system/tokens.json");
    std::fs::write(out.join("tokens.slint"), gen::tokens_slint(&src)).unwrap();
    println!("cargo:rerun-if-changed=../../shell/design-system");
    println!("cargo:rerun-if-changed=../../shell/ui");
    println!("cargo:rerun-if-changed=ui");
    let config = slint_build::CompilerConfiguration::new()
        .with_include_paths(vec![out.clone()])
        .with_style("cupertino-light".into());
    slint_build::compile_with_config("ui/preview.slint", config).expect("compiling the Slint UI");
}
