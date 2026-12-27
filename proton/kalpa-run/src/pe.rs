//! What kind of file was asked for, from its own header rather than its name.

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    X64,
    /// 32-bit: Wine runs it on the 64-bit libraries (new WoW64).
    X86,
    /// An installer package: msiexec opens it.
    Msi,
}

const OLE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

pub fn kind(path: &Path) -> Result<Kind, String> {
    let name = path.display();
    let mut f = File::open(path).map_err(|e| format!("{name}: {e}"))?;
    if !f.metadata().map_err(|e| format!("{name}: {e}"))?.is_file() {
        return Err(format!("{name} isn't a file"));
    }
    read(&mut f, path.extension().is_some_and(|e| e.eq_ignore_ascii_case("msi"))).map_err(|e| match e {
        Bad::Io(e) if e.kind() != io::ErrorKind::UnexpectedEof => format!("{name}: {e}"),
        Bad::Io(_) | Bad::NotWindows => format!("{name} isn't a Windows program"),
        Bad::Machine(0xAA64) => format!("{name} is for Arm Windows, which Kalpa can't run yet"),
        Bad::Machine(m) => format!("{name} is for a processor Kalpa can't run ({m:#06x})"),
        Bad::Dll => format!("{name} is a library, not a program"),
    })
}

#[derive(Debug)]
enum Bad {
    Io(io::Error),
    NotWindows,
    Machine(u16),
    Dll,
}

impl From<io::Error> for Bad {
    fn from(e: io::Error) -> Bad {
        Bad::Io(e)
    }
}

fn read(f: &mut (impl Read + Seek), msi: bool) -> Result<Kind, Bad> {
    let mut dos = [0u8; 64];
    f.read_exact(&mut dos)?;
    if msi && dos[..8] == OLE {
        return Ok(Kind::Msi);
    }
    if &dos[..2] != b"MZ" {
        return Err(Bad::NotWindows);
    }
    let at = u32::from_le_bytes([dos[60], dos[61], dos[62], dos[63]]);
    f.seek(SeekFrom::Start(at.into()))?;
    let mut pe = [0u8; 24];
    f.read_exact(&mut pe)?;
    if &pe[..4] != b"PE\0\0" {
        return Err(Bad::NotWindows);
    }
    if u16::from_le_bytes([pe[22], pe[23]]) & 0x2000 != 0 {
        return Err(Bad::Dll);
    }
    match u16::from_le_bytes([pe[4], pe[5]]) {
        0x8664 => Ok(Kind::X64),
        0x014C => Ok(Kind::X86),
        m => Err(Bad::Machine(m)),
    }
}

#[cfg(test)]
pub fn sample(machine: u16, flags: u16) -> Vec<u8> {
    let mut v = vec![0u8; 0x80 + 24];
    v[..2].copy_from_slice(b"MZ");
    v[60] = 0x80;
    v[0x80..0x84].copy_from_slice(b"PE\0\0");
    v[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
    v[0x96..0x98].copy_from_slice(&flags.to_le_bytes());
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn go(v: Vec<u8>, msi: bool) -> Result<Kind, Bad> {
        read(&mut Cursor::new(v), msi)
    }

    #[test]
    fn knows_programs_by_their_header() {
        assert_eq!(go(sample(0x8664, 2), false).unwrap(), Kind::X64);
        assert_eq!(go(sample(0x014C, 2), false).unwrap(), Kind::X86);
        assert!(matches!(go(sample(0xAA64, 2), false), Err(Bad::Machine(0xAA64))));
        assert!(matches!(go(sample(0x8664, 0x2000), false), Err(Bad::Dll)));
        let mut ole = OLE.to_vec();
        ole.resize(64, 0);
        assert_eq!(go(ole.clone(), true).unwrap(), Kind::Msi);
        assert!(matches!(go(ole, false), Err(Bad::NotWindows)));
    }

    #[test]
    fn broken_files_are_refused() {
        assert!(go(b"MZ".to_vec(), false).is_err());
        assert!(matches!(go(vec![b'#'; 200], false), Err(Bad::NotWindows)));
        let mut far = sample(0x8664, 2);
        far[60..64].copy_from_slice(&[0xFF; 4]);
        assert!(go(far, false).is_err(), "a header past the end");
    }
}
