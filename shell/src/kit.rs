//! Helpers for ui/kit.slint.

/// SVG paths for `Graph`: the line through `values` (oldest first, scaled so
/// `max` is the top) across a 100×40 box, and the area under it.
pub fn graph_path(values: &[f64], max: f64) -> (String, String) {
    if values.len() < 2 || max <= 0.0 {
        return ("M 0 40 L 100 40".into(), "M 0 40 L 100 40 Z".into());
    }
    let step = 100.0 / (values.len() - 1) as f64;
    let mut line = String::new();
    for (i, v) in values.iter().enumerate() {
        let y = 39.0 - (v / max).clamp(0.0, 1.0) * 37.0;
        line.push_str(&format!("{} {:.2} {:.2} ", if i == 0 { "M" } else { "L" }, i as f64 * step, y));
    }
    let area = format!("{line}L 100 40 L 0 40 Z");
    (line, area)
}

#[cfg(test)]
mod tests {
    #[test]
    fn graph_spans_the_box() {
        let (line, area) = super::graph_path(&[0.0, 50.0, 100.0], 100.0);
        assert!(line.starts_with("M 0.00 39.00"));
        assert!(line.trim_end().ends_with("100.00 2.00"));
        assert!(area.ends_with("Z"));
    }
}
