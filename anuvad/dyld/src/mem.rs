//! The memory functions compiled code expects to find (there's no C
//! library). Volatile accesses keep the compiler from turning these loops
//! back into calls to themselves.

#![allow(suspicious_runtime_symbol_definitions)]

#[no_mangle]
pub unsafe extern "C" fn memcpy(d: *mut u8, s: *const u8, n: usize) -> *mut u8 {
    let mut i = 0;
    while i + 8 <= n && (d as usize | s as usize) % 8 == 0 {
        core::ptr::write_volatile(d.add(i) as *mut u64, core::ptr::read_volatile(s.add(i) as *const u64));
        i += 8;
    }
    while i < n {
        core::ptr::write_volatile(d.add(i), core::ptr::read_volatile(s.add(i)));
        i += 1;
    }
    d
}

#[no_mangle]
pub unsafe extern "C" fn memmove(d: *mut u8, s: *const u8, n: usize) -> *mut u8 {
    if (d as usize) <= (s as usize) || (d as usize) >= (s as usize) + n {
        return memcpy(d, s, n);
    }
    let mut i = n;
    while i > 0 {
        i -= 1;
        core::ptr::write_volatile(d.add(i), core::ptr::read_volatile(s.add(i)));
    }
    d
}

#[no_mangle]
pub unsafe extern "C" fn memset(d: *mut u8, c: i32, n: usize) -> *mut u8 {
    let mut i = 0;
    while i < n {
        core::ptr::write_volatile(d.add(i), c as u8);
        i += 1;
    }
    d
}

#[no_mangle]
pub unsafe extern "C" fn memcmp(a: *const u8, b: *const u8, n: usize) -> i32 {
    let mut i = 0;
    while i < n {
        let (x, y) = (core::ptr::read_volatile(a.add(i)), core::ptr::read_volatile(b.add(i)));
        if x != y {
            return x as i32 - y as i32;
        }
        i += 1;
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn bcmp(a: *const u8, b: *const u8, n: usize) -> i32 {
    memcmp(a, b, n)
}

#[no_mangle]
pub unsafe extern "C" fn strlen(s: *const u8) -> usize {
    let mut n = 0;
    while core::ptr::read_volatile(s.add(n)) != 0 {
        n += 1;
    }
    n
}

/// compiler-builtins asks this whether the CPU has LSE atomics, from a
/// constructor dyld never runs; 0 keeps the plain load/store-exclusive code.
#[cfg(target_arch = "aarch64")]
#[no_mangle]
pub extern "C" fn getauxval(_: usize) -> usize {
    0
}

/// The stack protector's canary, for C code in Rust's runtime built with it
/// (Kalpa's is). arm64 reads this variable; x86_64 reads %fs:0x28, which
/// `guard_init` points at a block of dyld's own.
#[no_mangle]
pub static mut __stack_chk_guard: usize = 0x5a17_c3e9_8d24_b06f;

#[no_mangle]
pub extern "C" fn __stack_chk_fail() -> ! {
    crate::die!("internal error: stack smashing detected");
}

#[cfg(target_arch = "x86_64")]
static mut FS_BLOCK: [usize; 8] = [0; 8];

/// A random canary, set before any protected code runs. libSystem later
/// takes %gs for its own thread data; %fs stays dyld's.
pub fn guard_init() {
    let mut r = [0u8; 8];
    crate::sys::getrandom(&mut r);
    let g = usize::from_le_bytes(r) & !0xff;
    unsafe {
        __stack_chk_guard = g;
        #[cfg(target_arch = "x86_64")]
        {
            let block = core::ptr::addr_of_mut!(FS_BLOCK);
            (*block)[0] = block as usize;
            (*block)[5] = g;
            crate::sys::arch_prctl_set_fs(block as usize);
        }
    }
}
