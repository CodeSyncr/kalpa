//! `hw.tdp.set` and `hw.fan.curve` (CLAUDE.md §6.3), called through
//! `InvokeIntent`. The registry they are announced to comes with aid (Phase
//! 7); until then `kalpa-hw intents` prints the spec.

use crate::{fan::Point, hw::Hw};
use serde::Deserialize;

pub const SPEC: &str = include_str!("intents.json");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tdp {
    watts: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Curve {
    /// None or empty: the firmware's own curve.
    #[serde(default)]
    points: Vec<Point>,
}

pub fn invoke(hw: &mut Hw, name: &str, params: &str) -> Result<(), String> {
    let bad = |e: serde_json::Error| format!("{name}: {e}");
    match name {
        "hw.tdp.set" => {
            let p: Tdp = serde_json::from_str(params).map_err(bad)?;
            hw.set_tdp(p.watts)
        }
        "hw.fan.curve" => {
            let p: Curve = serde_json::from_str(params).map_err(bad)?;
            hw.set_fan(p.points)
        }
        _ => Err(format!("no intent {name:?}")),
    }
}
