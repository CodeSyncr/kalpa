//! With ANUVAD_MISSING=trap, a program starts even when Anuvad lacks some of
//! the macOS functions it imports. Each missing one is bound to a small stub
//! that, if it's ever called, names the function and stops the program.

use crate::sys;
use alloc::vec::Vec;
use core::cell::UnsafeCell;

const STUB: usize = 32;
const PAGE: usize = 4096;

struct Pages(UnsafeCell<(usize, usize)>); // (next free stub, end of its page)
unsafe impl Sync for Pages {}
static PAGES: Pages = Pages(UnsafeCell::new((0, 0)));

/// The address of a new stub for the missing function `name`.
pub fn stub(name: &[u8]) -> u64 {
    let mut z = Vec::with_capacity(name.len() + 1);
    z.extend_from_slice(name);
    z.push(0);
    let name_ptr = z.leak().as_ptr() as u64;
    let handler = crate::api::missing_called as *const () as usize as u64;
    let st = unsafe { &mut *PAGES.0.get() };
    if st.0 + STUB > st.1 {
        let p = match sys::mmap(0, PAGE, sys::PROT_READ | sys::PROT_WRITE, sys::MAP_PRIVATE | sys::MAP_ANONYMOUS, -1, 0) {
            Ok(p) => p,
            Err(e) => crate::die!("no memory for a stub: {}", sys::strerror(e)),
        };
        *st = (p, p + PAGE);
    }
    let at = st.0;
    st.0 += STUB;
    let page = at & !(PAGE - 1);
    let _ = sys::mprotect(page, PAGE, sys::PROT_READ | sys::PROT_WRITE);
    let code = unsafe { core::slice::from_raw_parts_mut(at as *mut u8, STUB) };
    write_stub(code, name_ptr, handler);
    let _ = sys::mprotect(page, PAGE, sys::PROT_READ | sys::PROT_EXEC);
    flush(at, STUB);
    at as u64
}

/// ldr x0, name; ldr x16, handler; br x16
#[cfg(target_arch = "aarch64")]
fn write_stub(code: &mut [u8], name: u64, handler: u64) {
    let words: [u32; 4] = [
        0x5800_0080, // ldr x0, #16
        0x5800_00b0, // ldr x16, #20 (offset 24)
        0xd61f_0200, // br x16
        0xd503_201f, // nop
    ];
    for (i, w) in words.iter().enumerate() {
        code[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    code[16..24].copy_from_slice(&name.to_le_bytes());
    code[24..32].copy_from_slice(&handler.to_le_bytes());
}

/// movabs rdi, name; movabs rax, handler; jmp rax
#[cfg(target_arch = "x86_64")]
fn write_stub(code: &mut [u8], name: u64, handler: u64) {
    code[0..2].copy_from_slice(&[0x48, 0xbf]);
    code[2..10].copy_from_slice(&name.to_le_bytes());
    code[10..12].copy_from_slice(&[0x48, 0xb8]);
    code[12..20].copy_from_slice(&handler.to_le_bytes());
    code[20..22].copy_from_slice(&[0xff, 0xe0]);
    for b in &mut code[22..] {
        *b = 0xcc;
    }
}

/// New code must reach the instruction cache before it runs (arm64 doesn't keep them coherent).
#[cfg(target_arch = "aarch64")]
fn flush(start: usize, len: usize) {
    unsafe {
        let ctr: u64;
        core::arch::asm!("mrs {}, ctr_el0", out(reg) ctr);
        let dline = 4usize << ((ctr >> 16) & 0xf);
        let iline = 4usize << (ctr & 0xf);
        let mut a = start & !(dline - 1);
        while a < start + len {
            core::arch::asm!("dc cvau, {}", in(reg) a);
            a += dline;
        }
        core::arch::asm!("dsb ish");
        let mut a = start & !(iline - 1);
        while a < start + len {
            core::arch::asm!("ic ivau, {}", in(reg) a);
            a += iline;
        }
        core::arch::asm!("dsb ish", "isb");
    }
}

#[cfg(target_arch = "x86_64")]
fn flush(_: usize, _: usize) {}
