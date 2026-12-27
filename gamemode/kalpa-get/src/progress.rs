//! One percentage for several downloads, each counted by its size.

#[derive(Default)]
pub struct Progress {
    sizes: Vec<u64>,
    /// How many have begun.
    begun: usize,
    said: Option<u32>,
}

impl Progress {
    pub fn new(sizes: impl Iterator<Item = u64>) -> Progress {
        // Unpacking takes a moment even when there is nothing to download.
        Progress { sizes: sizes.map(|s| s.max(1 << 20)).collect(), begun: 0, said: None }
    }

    pub fn next(&mut self) {
        self.begun += 1;
    }

    /// The whole's percentage, with the current one at `percent`; None if that
    /// is no further than last time. 100 is for when it is all in place.
    pub fn at(&mut self, percent: i32) -> Option<u32> {
        let total: u64 = self.sizes.iter().sum();
        let i = self.begun.checked_sub(1)?;
        let now = *self.sizes.get(i)?;
        let before: u64 = self.sizes[..i].iter().sum();
        let done = before as f64 + now as f64 * f64::from(percent.clamp(0, 100)) / 100.0;
        let n = ((done * 100.0 / total as f64) as u32).min(99);
        if self.said.is_some_and(|s| n <= s) {
            return None;
        }
        self.said = Some(n);
        Some(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    #[test]
    fn big_downloads_count_for_more() {
        let mut p = Progress::new([300 * MB, 100 * MB].into_iter());
        assert_eq!(p.at(50), None, "nothing has begun");
        p.next();
        assert_eq!((p.at(0), p.at(50), p.at(100)), (Some(0), Some(37), Some(75)));
        p.next();
        assert_eq!((p.at(0), p.at(50), p.at(100)), (None, Some(87), Some(99)));
    }

    #[test]
    fn it_never_goes_back_or_past_the_end() {
        let mut p = Progress::new([0, 0].into_iter());
        p.next();
        assert_eq!((p.at(80), p.at(20), p.at(-5), p.at(900)), (Some(40), None, None, Some(50)));
        p.next();
        p.next();
        assert_eq!(p.at(50), None, "more than were promised");
    }
}
