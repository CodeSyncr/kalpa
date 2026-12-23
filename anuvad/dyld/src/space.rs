//! Keeps a Mac program's memory where macOS would put it.
//!
//! macOS on arm64 maps nothing at or above MACH_VM_MAX_ADDRESS,
//! 0x7FFFFE000000, and the Objective-C runtime depends on it: a class
//! pointer kept in an object's isa has 47 bits, so a class above that
//! address comes back cut short. Linux on arm64 hands out addresses up to
//! 1 << 48 and starts at the top. So before anything is loaded, every free
//! range from that limit up to the stack is mapped with no access, and
//! everything after lands below it as on a Mac. The range just under the
//! stack is left free, as much as the stack may grow by.
//!
//! On x86_64 Linux and macOS share the same 47-bit space; arm64 kernels
//! with 39-bit addresses have nothing above the limit. Neither needs this.

#[cfg(target_arch = "aarch64")]
use crate::sys;

#[cfg(target_arch = "aarch64")]
const MAC_VM_MAX: usize = 0x7FFF_FE00_0000;

#[cfg(target_arch = "aarch64")]
const MAP_NORESERVE: usize = 0x4000;
#[cfg(target_arch = "aarch64")]
const EEXIST: isize = 17;
/// Linux keeps up to 256 pages unmapped below a stack; 64 KiB pages make that 16 MiB.
#[cfg(target_arch = "aarch64")]
const STACK_GUARD: usize = 16 << 20;
/// For a stack limit of "unlimited".
#[cfg(target_arch = "aarch64")]
const STACK_MOST: usize = 4 << 30;

/// `sp` is the stack pointer the program started with; `page` the page size.
#[cfg(target_arch = "aarch64")]
pub fn limit(sp: usize, page: usize) {
    let grow = match sys::stack_limit() {
        Some(n) if n < STACK_MOST => n,
        _ => STACK_MOST,
    };
    let top = (sp & !(page - 1)).saturating_sub(grow + STACK_GUARD);
    if top > MAC_VM_MAX {
        reserve(MAC_VM_MAX, top, page);
    }
}

#[cfg(not(target_arch = "aarch64"))]
pub fn limit(_sp: usize, _page: usize) {}

/// Maps every free page in [lo, hi) with no access. A range that overlaps
/// something already mapped is halved until the pieces fit around it.
#[cfg(target_arch = "aarch64")]
fn reserve(lo: usize, hi: usize, page: usize) {
    if hi <= lo || hi - lo < page {
        return;
    }
    let flags = sys::MAP_PRIVATE | sys::MAP_ANONYMOUS | sys::MAP_FIXED_NOREPLACE | MAP_NORESERVE;
    match sys::mmap(lo, hi - lo, sys::PROT_NONE, flags, -1, 0) {
        Ok(at) if at == lo => {}
        // Kernels before 4.17 treat MAP_FIXED_NOREPLACE as a hint: give back what landed elsewhere.
        Ok(at) => sys::munmap(at, hi - lo),
        Err(sys::Errno(EEXIST)) if hi - lo > page => {
            let mid = lo + ((hi - lo) / 2 & !(page - 1));
            reserve(lo, mid.max(lo + page), page);
            reserve(mid.max(lo + page), hi, page);
        }
        Err(_) => {}
    }
}
