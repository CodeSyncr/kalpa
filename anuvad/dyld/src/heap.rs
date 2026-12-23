//! dyld's memory: chunks from mmap, handed out in order. dyld keeps what it
//! loads for the life of the process, so nothing small is ever given back.

use crate::sys;
use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};

const CHUNK: usize = 1 << 20;

pub struct Heap {
    lock: AtomicBool,
    state: UnsafeCell<(usize, usize)>, // (next, end)
}

unsafe impl Sync for Heap {}

impl Heap {
    pub const fn new() -> Self {
        Heap { lock: AtomicBool::new(false), state: UnsafeCell::new((0, 0)) }
    }
}

fn round_up(n: usize, to: usize) -> usize {
    (n + to - 1) & !(to - 1)
}

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        // Big blocks get their own mapping, given back when freed.
        if l.size() >= CHUNK / 4 {
            return match sys::mmap(0, round_up(l.size(), 4096), sys::PROT_READ | sys::PROT_WRITE, sys::MAP_PRIVATE | sys::MAP_ANONYMOUS, -1, 0) {
                Ok(p) => p as *mut u8,
                Err(_) => core::ptr::null_mut(),
            };
        }
        while self.lock.swap(true, Ordering::Acquire) {
            core::hint::spin_loop();
        }
        let st = &mut *self.state.get();
        let mut p = round_up(st.0, l.align());
        if st.0 == 0 || p + l.size() > st.1 {
            match sys::mmap(0, CHUNK, sys::PROT_READ | sys::PROT_WRITE, sys::MAP_PRIVATE | sys::MAP_ANONYMOUS, -1, 0) {
                Ok(c) => {
                    *st = (c, c + CHUNK);
                    p = round_up(c, l.align());
                }
                Err(_) => {
                    self.lock.store(false, Ordering::Release);
                    return core::ptr::null_mut();
                }
            }
        }
        st.0 = p + l.size();
        self.lock.store(false, Ordering::Release);
        p as *mut u8
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        if l.size() >= CHUNK / 4 {
            sys::munmap(p as usize, round_up(l.size(), 4096));
        }
    }
}
