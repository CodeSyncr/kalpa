//! A screen's HDR mode (docs/adr/0043): what its EDID says it can show, and
//! the connector properties that switch it. What is drawn is colour.rs's.

use crate::colour::{Description, Points, Screen};
use smithay::reexports::drm::control::{atomic::AtomicModeReq, connector, property, AtomicCommitFlags, Device};
use std::io;

/// What a screen may leave out: how bright it gets.
const USUAL_MAX: u32 = 1000;

/// HDR10 as the screen describes it in its EDID. None if it has none, or
/// can't be sent BT.2020 colours as RGB.
pub fn from_edid(edid: &[u8]) -> Option<Screen> {
    let (base, extensions) = edid.split_at_checked(128)?;
    if !base.starts_with(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]) {
        return None;
    }
    let (mut light, mut wide) = (None, false);
    // CTA-861 extensions: blocks of data from byte 4 to where byte 2 says.
    for e in extensions.chunks_exact(128).filter(|e| e[0] == 2 && e[1] >= 3) {
        let end = (e[2] as usize).clamp(4, 127);
        let mut at = 4;
        while at < end {
            let (tag, len) = (e[at] >> 5, (e[at] & 31) as usize);
            let Some(data) = e.get(at + 1..at + 1 + len).filter(|_| at + 1 + len <= end) else { break };
            match (tag, data) {
                (7, [5, colours, ..]) => wide |= colours & 0x80 != 0,
                // Bit 2 is the PQ curve, and bit 0 of the next metadata of type 1.
                (7, [6, curves, kinds, rest @ ..]) if curves & 4 != 0 && kinds & 1 != 0 => {
                    let nits = |i: usize| rest.get(i).filter(|v| **v > 0).map(|v| 50.0 * (*v as f64 / 32.0).exp2());
                    let max = nits(0).map_or(USUAL_MAX, |n| n.round() as u32);
                    let min = rest.get(2).map_or(0.0, |v| (*v as f64 / 255.0).powi(2) / 100.0 * max as f64);
                    light = Some((max, nits(1).map_or(max, |n| n.round() as u32).min(max), (min * 10_000.0).round() as u32));
                }
                _ => {}
            }
            at += 1 + len;
        }
    }
    let (max, max_all, min) = light.filter(|_| wide)?;
    Some(Screen { max, max_all, min, points: points(base) })
}

/// Bytes 25 to 34: ten bits each, the lowest two packed in front.
fn points(b: &[u8]) -> Points {
    let v = |hi: usize, lo: usize, shift: u8| ((((b[hi] as i64) << 2) | (b[lo] >> shift & 3) as i64) * 1_000_000 / 1024) as i32;
    [v(27, 25, 6), v(28, 25, 4), v(29, 25, 2), v(30, 25, 0), v(31, 26, 6), v(32, 26, 4), v(33, 26, 2), v(34, 26, 0)]
}

/// The kernel's struct hdr_output_metadata, with CTA-861's static metadata.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Metadata {
    kind: u32,
    curve: u8,
    kind_again: u8,
    /// Red, green, blue, white; in 0.00002
    points: [u16; 8],
    /// cd/m²
    max: u16,
    /// 0.0001 cd/m²
    min: u16,
    max_cll: u16,
    max_fall: u16,
}

impl Metadata {
    /// What `game` said of its picture, and where it said nothing, the screen.
    pub fn new(game: &Description, screen: &Screen) -> Metadata {
        let short = |v: u32| v.min(u16::MAX as u32) as u16;
        let (min, max) = game.made_for.unwrap_or((screen.min, screen.max));
        Metadata {
            curve: 2, // PQ
            points: game.made_on.unwrap_or(screen.points).map(|v| (v / 20).clamp(0, 50_000) as u16),
            max: short(max),
            min: short(min),
            max_cll: short(game.max_cll),
            max_fall: short(game.max_fall),
            ..Default::default()
        }
    }
}

struct Properties {
    metadata: property::Handle,
    colorspace: property::Handle,
    ordinary: u64,
    bt2020: u64,
    /// Bits per colour: the property, what it was, and what HDR needs
    depth: Option<(property::Handle, u64, u64)>,
}

/// One connector's HDR mode.
pub struct Switch {
    properties: Option<Properties>,
    /// What the screen has been told
    pub shown: Option<Metadata>,
    /// It may show something else: left in HDR by another program, or shown
    /// by one while we were away.
    pub stale: bool,
}

impl Switch {
    /// The switch, and the screen's HDR if both it and the driver have it.
    pub fn new(dev: &impl Device, conn: connector::Handle) -> (Switch, Option<Screen>) {
        let none = Switch { properties: None, shown: None, stale: false };
        let Ok(set) = dev.get_properties(conn) else { return (none, None) };
        let (mut metadata, mut colorspace, mut depth, mut edid) = (None, None, None, None);
        for (handle, value) in &set {
            let Ok(info) = dev.get_property(*handle) else { continue };
            match (info.name().to_bytes(), info.value_type()) {
                (b"HDR_OUTPUT_METADATA", _) => metadata = Some((*handle, *value)),
                (b"Colorspace", property::ValueType::Enum(all)) => {
                    let find = |name: &[u8]| all.values().1.iter().find(|e| e.name().to_bytes() == name).map(|e| e.value());
                    colorspace = find(b"Default").zip(find(b"BT2020_RGB")).map(|(d, b)| (*handle, d, b));
                }
                (b"max bpc", property::ValueType::UnsignedRange(_, most)) => depth = Some((*handle, *value, 10.min(most).max(*value))),
                (b"EDID", _) if *value != 0 => edid = dev.get_property_blob(*value).ok(),
                _ => {}
            }
        }
        let (Some((metadata, left)), Some((colorspace, ordinary, bt2020))) = (metadata, colorspace) else { return (none, None) };
        let screen = edid.as_deref().and_then(from_edid);
        let properties = Some(Properties { metadata, colorspace, ordinary, bt2020, depth });
        (Switch { properties, shown: None, stale: left != 0 }, screen)
    }

    /// Switch the screen; it may go black for a moment. No frame may be pending.
    pub fn set(&mut self, dev: &impl Device, conn: connector::Handle, to: Option<Metadata>) -> io::Result<()> {
        let Some(p) = &self.properties else {
            self.stale = false;
            return if to.is_none() { Ok(()) } else { Err(io::ErrorKind::Unsupported.into()) };
        };
        let blob = match &to {
            Some(m) => Some(u64::from(dev.create_property_blob(m)?)),
            None => None,
        };
        let mut req = AtomicModeReq::new();
        let mut put = |prop, value| req.add_raw_property(conn.into(), prop, value);
        put(p.metadata, blob.unwrap_or(0));
        put(p.colorspace, if to.is_some() { p.bt2020 } else { p.ordinary });
        if let Some((prop, was, deep)) = p.depth {
            put(prop, if to.is_some() { deep } else { was });
        }
        let done = dev.atomic_commit(AtomicCommitFlags::ALLOW_MODESET, req);
        if let Some(b) = blob {
            // The connector keeps it while it needs it.
            let _ = dev.destroy_property_blob(b);
        }
        done?;
        self.shown = to;
        self.stale = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A monitor with one CTA extension holding `blocks`.
    fn edid(blocks: &[&[u8]]) -> Vec<u8> {
        let mut e = vec![0; 256];
        e[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
        // sRGB's points, as monitors have them
        e[25..35].copy_from_slice(&[0xee, 0x91, 0xa3, 0x54, 0x4c, 0x99, 0x26, 0x0f, 0x50, 0x54]);
        let data = blocks.concat();
        e[128..132].copy_from_slice(&[2, 3, 4 + data.len() as u8, 0]);
        e[132..132 + data.len()].copy_from_slice(&data);
        e
    }
    const WIDE: &[u8] = &[7 << 5 | 3, 5, 0x80, 0];
    const HDR: &[u8] = &[7 << 5 | 6, 6, 0b101, 1, 138, 96, 18];
    const VIDEO: &[u8] = &[2 << 5 | 2, 16, 4];

    #[test]
    fn a_screen_with_hdr() {
        let s = from_edid(&edid(&[VIDEO, WIDE, HDR])).unwrap();
        assert_eq!((s.max, s.max_all, s.min), (993, 400, 495));
        let near = |a: i32, b: i32| (a - b).abs() < 1500;
        assert!(near(s.points[0], 640_000) && near(s.points[3], 600_000) && near(s.points[6], 312_700), "{:?}", s.points);
        // How bright it is may be left out.
        let s = from_edid(&edid(&[WIDE, &[7 << 5 | 3, 6, 0b100, 1]])).unwrap();
        assert_eq!((s.max, s.max_all, s.min), (1000, 1000, 0));
    }

    #[test]
    fn screens_without() {
        for blocks in [&[][..], &[VIDEO, WIDE], &[HDR], &[WIDE, &[7 << 5 | 3, 6, 0b001, 1]]] {
            assert_eq!(from_edid(&edid(blocks)), None);
        }
        // Damaged ones: a block that runs past its end, a cut or empty EDID.
        assert_eq!(from_edid(&edid(&[&[7 << 5 | 31, 6, 4, 1]])), None);
        let whole = edid(&[WIDE, HDR]);
        for n in 0..whole.len() {
            assert_eq!(from_edid(&whole[..n]), None, "{n}");
        }
        assert_eq!(from_edid(&[0xff; 256]), None);
    }

    #[test]
    fn metadata_is_the_kernels() {
        assert_eq!(std::mem::size_of::<Metadata>(), 32, "the kernel refuses any other size");
        assert_eq!(std::mem::offset_of!(Metadata, points), 6);
        assert_eq!(std::mem::offset_of!(Metadata, max_fall), 28);
        let screen = from_edid(&edid(&[WIDE, HDR])).unwrap();
        let m = Metadata::new(&Description::SDR, &screen);
        assert_eq!((m.curve, m.max, m.min, m.max_cll), (2, 993, 495, 0));
        let game = Description { made_for: Some((1, 4000)), made_on: Some([708_000, 292_000, 170_000, 797_000, 131_000, 46_000, 312_700, 329_000]), max_cll: 90_000, ..Description::SDR };
        let m = Metadata::new(&game, &screen);
        assert_eq!((m.max, m.min, m.max_cll), (4000, 1, u16::MAX));
        assert_eq!(m.points, [35400, 14600, 8500, 39850, 6550, 2300, 15635, 16450]);
    }
}
