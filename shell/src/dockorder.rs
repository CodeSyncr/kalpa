//! The order of the dock's tiles, as dragging sets it (docs/design/dock-feel.md).
//! It is kept as a list of keys, a pinned app's kind or an open app's id, so
//! apps that are not open now find their place again. No Wayland in here:
//! tools/shell-preview shares it.

/// Enough for every app someone has dragged; the oldest fall off.
const KEEP: usize = 128;

/// Sorts `tiles` by their key's place in `order`. Those not in it keep the
/// order they came in, after the others.
pub fn sort<T>(tiles: &mut [T], order: &[String], key: impl Fn(&T) -> String) {
    tiles.sort_by_key(|t| {
        let k = key(t);
        order.iter().position(|o| *o == k).unwrap_or(usize::MAX)
    });
}

/// The order after the tile at `from` was dropped at `to`. `keys` are the
/// dock's tiles as they are now; keys only `old` has are kept at the end.
pub fn moved(keys: &[String], old: &[String], from: usize, to: usize) -> Vec<String> {
    let mut new = keys.to_vec();
    if from < new.len() && to < new.len() {
        let k = new.remove(from);
        new.insert(to, k);
    }
    for o in old {
        if !new.contains(o) {
            new.push(o.clone());
        }
    }
    new.truncate(KEEP);
    new
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_dropped_tile_stays_where_it_was_put() {
        let order = moved(&s(&["files", "browser", "text", "games"]), &[], 0, 2);
        assert_eq!(order, s(&["browser", "text", "files", "games"]));
        // Built again from the pins, it comes out the same.
        let mut tiles = s(&["files", "browser", "text", "games"]);
        sort(&mut tiles, &order, |t| t.clone());
        assert_eq!(tiles, order);
    }

    #[test]
    fn closed_apps_are_remembered_and_new_ones_go_last() {
        let order = moved(&s(&["files", "gimp"]), &s(&["files", "krita"]), 1, 0);
        assert_eq!(order, s(&["gimp", "files", "krita"]));
        let mut tiles = s(&["new", "files", "krita", "gimp"]);
        sort(&mut tiles, &order, |t| t.clone());
        assert_eq!(tiles, s(&["gimp", "files", "krita", "new"]));
    }

    #[test]
    fn a_place_that_is_not_there_changes_nothing() {
        assert_eq!(moved(&s(&["files"]), &[], 0, 5), s(&["files"]));
    }
}
