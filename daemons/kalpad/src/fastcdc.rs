//! Content-defined chunking, identical to `tools/kalpa/internal/update`
//! (ADR-0010). Both check `tests/update/fastcdc-vectors.json`.

pub const MIN_CHUNK: usize = 16 << 10;
pub const AVG_CHUNK: usize = 64 << 10;
pub const MAX_CHUNK: usize = 256 << 10;

const MASK_SMALL: u64 = ((1u64 << 18) - 1) << (64 - 18);
const MASK_LARGE: u64 = ((1u64 << 14) - 1) << (64 - 14);

/// SplitMix64, the generator behind the gear table.
pub struct SplitMix64(pub u64);

impl SplitMix64 {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

fn gear() -> &'static [u64; 256] {
    use std::sync::OnceLock;
    static GEAR: OnceLock<[u64; 256]> = OnceLock::new();
    GEAR.get_or_init(|| {
        let mut s = SplitMix64(0x6b61_6c70_61); // "kalpa"
        let mut t = [0u64; 256];
        for v in t.iter_mut() {
            *v = s.next();
        }
        t
    })
}

/// Length of the next chunk at the start of `b`, which holds at least
/// MAX_CHUNK bytes or everything that is left.
pub fn cut(b: &[u8]) -> usize {
    let g = gear();
    let mut n = b.len();
    if n <= MIN_CHUNK {
        return n;
    }
    n = n.min(MAX_CHUNK);
    let avg = AVG_CHUNK.min(n);
    let mut h: u64 = 0;
    let mut i = MIN_CHUNK;
    while i < avg {
        h = (h << 1).wrapping_add(g[b[i] as usize]);
        if h & MASK_SMALL == 0 {
            return i + 1;
        }
        i += 1;
    }
    while i < n {
        h = (h << 1).wrapping_add(g[b[i] as usize]);
        if h & MASK_LARGE == 0 {
            return i + 1;
        }
        i += 1;
    }
    n
}

/// Calls `f` for each chunk of `r` in order, with its offset.
pub fn chunks<R: std::io::Read>(
    mut r: R,
    mut f: impl FnMut(u64, &[u8]) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let mut buf = vec![0u8; 2 * MAX_CHUNK];
    let (mut len, mut eof, mut off) = (0usize, false, 0u64);
    loop {
        while !eof && len < MAX_CHUNK {
            let n = r.read(&mut buf[len..])?;
            if n == 0 {
                eof = true;
            }
            len += n;
        }
        if len == 0 {
            return Ok(());
        }
        let c = cut(&buf[..len]);
        f(off, &buf[..c])?;
        off += c as u64;
        buf.copy_within(c..len, 0);
        len -= c;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct Vector {
        name: String,
        seed: u64,
        size: usize,
        lengths: Vec<usize>,
    }

    fn data(seed: u64, n: usize) -> Vec<u8> {
        let mut s = SplitMix64(seed);
        let mut b = Vec::with_capacity(n + 8);
        while b.len() < n {
            b.extend_from_slice(&s.next().to_le_bytes());
        }
        b.truncate(n);
        b
    }

    #[test]
    fn matches_go_vectors() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/update/fastcdc-vectors.json");
        let vs: Vec<Vector> = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert!(!vs.is_empty());
        for v in vs {
            let b = if v.name.starts_with("zeros") { vec![0u8; v.size] } else { data(v.seed, v.size) };
            let mut got = Vec::new();
            chunks(&b[..], |_, c| {
                got.push(c.len());
                Ok(())
            })
            .unwrap();
            assert_eq!(got, v.lengths, "{}", v.name);
        }
    }
}
