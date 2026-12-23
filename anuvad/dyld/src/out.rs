//! Messages on standard error.

use core::fmt::{self, Write};

pub struct Stderr;

impl Write for Stderr {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let mut b = s.as_bytes();
        while !b.is_empty() {
            match crate::sys::write(2, b) {
                Ok(n) if n > 0 => b = &b[n..],
                _ => return Err(fmt::Error),
            }
        }
        Ok(())
    }
}

/// Bytes shown as text (paths and symbol names are bytes on Linux).
pub struct Show<'a>(pub &'a [u8]);

impl fmt::Display for Show<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for chunk in self.0.utf8_chunks() {
            f.write_str(chunk.valid())?;
            for b in chunk.invalid() {
                write!(f, "\\x{b:02x}")?;
            }
        }
        Ok(())
    }
}

#[macro_export]
macro_rules! eprintln {
    ($($t:tt)*) => {{
        use core::fmt::Write;
        let _ = writeln!($crate::out::Stderr, $($t)*);
    }};
}

/// Prints "anuvad-dyld: ..." and exits as macOS's dyld does when a launch fails.
#[macro_export]
macro_rules! die {
    ($($t:tt)*) => {{
        $crate::eprintln!("anuvad-dyld: {}", format_args!($($t)*));
        $crate::sys::exit(134)
    }};
}
