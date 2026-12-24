//! Turns design-system/tokens.json into `tokens.slint`, the `Tokens` global.
//! Shared by shell/build.rs and shell/preview/build.rs.

use std::fmt::Write as _;

pub fn tokens_slint(json_text: &str) -> String {
    let json: serde_json::Value = serde_json::from_str(json_text).expect("tokens.json is not valid JSON");
    let mut s = String::from("// Generated from design-system/tokens.json by design-system/gen.rs. Do not edit.\nexport global Tokens {\n");
    let obj = |k: &str| json.get(k).and_then(|v| v.as_object()).cloned().unwrap_or_default();
    for (k, v) in obj("color") {
        writeln!(s, "    out property <color> {k}: {};", v.as_str().expect("colour")).unwrap();
    }
    for (k, v) in obj("radius") {
        writeln!(s, "    out property <length> radius-{k}: {}px;", v).unwrap();
    }
    for (k, v) in obj("font") {
        writeln!(s, "    out property <string> font-{k}: \"{}\";", v.as_str().expect("font")).unwrap();
    }
    for (k, v) in obj("size") {
        writeln!(s, "    out property <length> size-{k}: {}px;", v).unwrap();
    }
    for (k, v) in obj("motion") {
        if let Some(ms) = k.strip_suffix("-ms") {
            writeln!(s, "    out property <duration> {ms}: {}ms;", v).unwrap();
        }
    }
    s.push_str("}\n");
    s
}
