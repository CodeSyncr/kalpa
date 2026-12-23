//! anuvad-dyld: runs a Mac program on Linux (ADR-A003).
//!
//!     anuvad-dyld PROGRAM [ARGUMENT...]
//!
//! It loads the program and the Mac libraries it links (from the Anuvad
//! root, /usr/lib/anuvad/root, or $ANUVAD_ROOT), fixes them up and binds
//! their imports as macOS's dyld would, runs their initializers, then
//! calls main and passes what it returns to libSystem's exit.
//!
//! ANUVAD_MISSING=trap starts a program whose imports Anuvad can't all
//! satisfy; it stops only if one of the missing functions is called.
//! DYLD_PRINT_LIBRARIES=1 lists each image as it's loaded.

#![no_std]
#![no_main]

extern crate alloc;

mod api;
mod heap;
mod loader;
mod macho;
mod mem;
mod out;
mod space;
mod sys;
mod trap;

use alloc::vec::Vec;
use core::cell::UnsafeCell;
use loader::{st, Loader};
use out::Show;

#[global_allocator]
static HEAP: heap::Heap = heap::Heap::new();

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    eprintln!("anuvad-dyld: internal error: {info}");
    sys::exit(134)
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _start",
    "_start:",
    "mov x29, #0",
    "mov x30, #0",
    "mov x0, sp",
    "bl {start}",
    "brk #1",
    start = sym start,
);

#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".globl _start",
    "_start:",
    "xor ebp, ebp",
    "mov rdi, rsp",
    "and rsp, -16",
    "call {start}",
    "ud2",
    start = sym start,
);

const DEFAULT_ROOT: &[u8] = b"/usr/lib/anuvad/root";

struct Static<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Static<T> {}

/// What dyld hands initializers as ProgramVars, when libSystem doesn't own them.
static ARGC: Static<i32> = Static(UnsafeCell::new(0));
static ARGV: Static<*const *const u8> = Static(UnsafeCell::new(core::ptr::null()));
static ENVIRON: Static<*const *const u8> = Static(UnsafeCell::new(core::ptr::null()));
static PROGNAME: Static<*const u8> = Static(UnsafeCell::new(core::ptr::null()));
static VARS: Static<Option<api::ProgramVars>> = Static(UnsafeCell::new(None));
static ARGS: Static<(isize, *const *const u8, *const *const u8, *const *const u8)> =
    Static(UnsafeCell::new((0, core::ptr::null(), core::ptr::null(), core::ptr::null())));

/// AT_PAGESZ from the auxiliary vector, which follows argv and the environment.
unsafe fn page_size(sp: *const usize) -> usize {
    let mut p = sp.add(*sp + 2);
    while *p != 0 {
        p = p.add(1);
    }
    p = p.add(1);
    while *p != AT_NULL {
        if *p == AT_PAGESZ {
            return *p.add(1);
        }
        p = p.add(2);
    }
    4096
}

unsafe fn c_bytes<'a>(p: *const u8) -> &'a [u8] {
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    core::slice::from_raw_parts(p, n)
}

fn env<'a>(envp: &[*const u8], name: &[u8]) -> Option<&'a [u8]> {
    for &e in envp {
        let s = unsafe { c_bytes(e) };
        if s.len() > name.len() && s.starts_with(name) && s[name.len()] == b'=' {
            return Some(&s[name.len() + 1..]);
        }
    }
    None
}

extern "C" fn start(sp: *const usize) -> ! {
    mem::guard_init();
    // Before anything is mapped: keep the program below macOS's highest address.
    space::limit(sp as usize, unsafe { page_size(sp) });
    let (argc, argv, envp) = unsafe {
        let argc = *sp;
        let argv = sp.add(1) as *const *const u8;
        let envp = argv.add(argc + 1);
        (argc, argv, envp)
    };
    let envs: Vec<*const u8> = unsafe {
        let mut v = Vec::new();
        let mut p = envp;
        while !(*p).is_null() {
            v.push(*p);
            p = p.add(1);
        }
        v
    };
    // The auxiliary vector follows the environment: (type, value) pairs to AT_NULL.
    let secure = unsafe {
        let mut a = envp.add(envs.len() + 1) as *const usize;
        let mut secure = false;
        while *a != AT_NULL {
            if *a == AT_SECURE {
                secure = *a.add(1) != 0;
            }
            a = a.add(2);
        }
        secure
    };
    if argc < 2 {
        eprintln!("usage: anuvad-dyld PROGRAM [ARGUMENT...]\n\nRuns a Mac program (Mach-O) on Linux.");
        sys::exit(2);
    }
    let given = unsafe { c_bytes(*argv.add(1)) };
    if given == b"--version" {
        eprintln!("anuvad-dyld {}", env!("CARGO_PKG_VERSION"));
        sys::exit(0);
    }

    let root = match env(&envs, b"ANUVAD_ROOT") {
        Some(r) if !r.is_empty() => r.to_vec(),
        _ => DEFAULT_ROOT.to_vec(),
    };
    loader::init(Loader {
        images: Vec::new(),
        root,
        main: 0,
        missing: Vec::new(),
        trap: env(&envs, b"ANUVAD_MISSING") == Some(b"trap"),
        print_libraries: matches!(env(&envs, b"DYLD_PRINT_LIBRARIES"), Some(v) if !v.is_empty() && v != b"0"),
    });

    // The program by its full path, so @executable_path works after a chdir.
    let mut path = Vec::new();
    if !given.starts_with(b"/") {
        let mut buf = [0u8; 4096];
        if let Ok(cwd) = sys::getcwd(&mut buf) {
            path.extend_from_slice(cwd);
            path.push(b'/');
        }
    }
    path.extend_from_slice(given);
    let path = tidy(&path);
    let l = st();
    if let Err(e) = l.load_main(&path) {
        die!("can't run {}: {}", Show(given), e);
    }
    l.fixup_all();
    report_missing();

    // The program's own arguments start at its path; apple[] tells libSystem where it is.
    let pargc = argc - 1;
    let pargv = unsafe { argv.add(1) };
    let mut exe = b"executable_path=".to_vec();
    exe.extend_from_slice(&l.images[l.main].path);
    let apple: &'static [*const u8; 2] = alloc::boxed::Box::leak(alloc::boxed::Box::new([exe.leak().as_ptr(), core::ptr::null()]));

    unsafe {
        *ARGS.0.get() = (pargc as isize, pargv, envp, apple.as_ptr());
        *ARGC.0.get() = pargc as i32;
        *ARGV.0.get() = pargv;
        *ENVIRON.0.get() = envp;
        let a0 = c_bytes(*pargv);
        let base = a0.iter().rposition(|&c| c == b'/').map_or(0, |i| i + 1);
        *PROGNAME.0.get() = (*pargv).add(base);
    }

    // libSystem first: everything else's initializers may call into it.
    let libsystem = l.images.iter().position(|i| i.id() == loader::LIBSYSTEM);
    let mut vars = api::ProgramVars {
        mh: l.images[l.main].base,
        argc: ARGC.0.get(),
        argv: ARGV.0.get(),
        environ: ENVIRON.0.get(),
        progname: PROGNAME.0.get(),
    };
    if let Some(ls) = libsystem {
        // libSystem's own copies, so a program that changes environ changes the one initializers see.
        let own = |name: &[u8]| l.lookup(ls, name, 0).map(|a| a as usize);
        unsafe {
            if let Some(a) = own(b"_NXArgc") {
                *(a as *mut i32) = pargc as i32;
                vars.argc = a as *mut i32;
            }
            if let Some(a) = own(b"_NXArgv") {
                *(a as *mut *const *const u8) = pargv;
                vars.argv = a as *mut _;
            }
            if let Some(a) = own(b"_environ") {
                *(a as *mut *const *const u8) = envp;
                vars.environ = a as *mut _;
            }
            if let Some(a) = own(b"___progname") {
                *(a as *mut *const u8) = *PROGNAME.0.get();
                vars.progname = a as *mut _;
            }
        }
    }
    unsafe { *VARS.0.get() = Some(vars) };
    let vars_ptr = unsafe { (*VARS.0.get()).as_ref().unwrap() as *const api::ProgramVars };
    let table = api::table(pargc as isize, pargv, envp, apple.as_ptr(), vars_ptr, secure);
    if let Some(ls) = libsystem {
        if let Some(f) = l.lookup(ls, b"___anuvad_libsystem_init", 0) {
            let f: extern "C" fn(*const api::Api) = unsafe { core::mem::transmute(f as usize) };
            f(table);
        }
    }
    run_initializers(l.main);

    let main = l.images[l.main].base + l.images[l.main].h.entry.unwrap() as usize;
    let main: extern "C" fn(i32, *const *const u8, *const *const u8, *const *const u8) -> i32 = unsafe { core::mem::transmute(main) };
    let status = main(pargc as i32, pargv, envp, apple.as_ptr());

    let exit = libsystem.and_then(|ls| st().lookup(ls, b"_exit", 0));
    match exit {
        Some(f) => {
            let f: extern "C" fn(i32) -> ! = unsafe { core::mem::transmute(f as usize) };
            f(status)
        }
        None => sys::exit(status),
    }
}

const AT_NULL: usize = 0;
const AT_SECURE: usize = 23;
const AT_PAGESZ: usize = 6;

/// An absolute path without "." or empty parts, and with ".." resolved.
fn tidy(p: &[u8]) -> Vec<u8> {
    let mut parts: Vec<&[u8]> = Vec::new();
    for c in p.split(|&b| b == b'/') {
        match c {
            b"" | b"." => {}
            b".." => {
                parts.pop();
            }
            _ => parts.push(c),
        }
    }
    let mut out = Vec::new();
    for c in parts {
        out.push(b'/');
        out.extend_from_slice(c);
    }
    if out.is_empty() {
        out.push(b'/');
    }
    out
}

/// macOS's dyld stops a launch that has an import nothing provides; so does
/// this one, naming them all, unless ANUVAD_MISSING=trap.
fn report_missing() {
    let l = st();
    if l.missing.is_empty() || l.trap {
        return;
    }
    let n = l.missing.len();
    for m in l.missing.iter().take(10) {
        eprintln!(
            "anuvad-dyld: Symbol not found: {}\n  Referenced from: {}\n  Expected in:     {}",
            Show(&m.symbol),
            Show(l.images[m.referenced_from].path()),
            Show(&m.expected_in)
        );
    }
    if n > 10 {
        eprintln!("anuvad-dyld: ...and {} more", n - 10);
    }
    eprintln!(
        "anuvad-dyld: Anuvad doesn't have {} of the macOS functions this program uses yet. \
         ANUVAD_MISSING=trap runs it anyway, stopping only if one of them is called.",
        if n == 1 { "one" } else { "some" }
    );
    sys::exit(134);
}

/// Runs the initializers of `from` and everything it depends on that hasn't
/// run yet, dependencies first.
pub fn run_initializers(from: usize) {
    let mut order = Vec::new();
    {
        let l = st();
        let mut seen = alloc::vec![false; l.images.len()];
        l.init_order(from, &mut seen, &mut order);
    }
    let (argc, argv, envp, apple) = unsafe { *ARGS.0.get() };
    let vars = unsafe { (*VARS.0.get()).as_ref().map_or(core::ptr::null(), |v| v as *const api::ProgramVars) };
    for i in order {
        let fns = {
            let l = st();
            if l.images[i].inited {
                continue;
            }
            l.images[i].inited = true;
            initializers(&l.images[i])
        };
        api::objc_init(i);
        for f in fns {
            let f: extern "C" fn(i32, *const *const u8, *const *const u8, *const *const u8, *const api::ProgramVars) =
                unsafe { core::mem::transmute(f) };
            f(argc as i32, argv, envp, apple, vars);
        }
    }
}

/// An image's initializer functions, in order (__mod_init_func pointers and __init_offsets).
fn initializers(img: &loader::Image) -> Vec<usize> {
    let mut out = Vec::new();
    for seg in &img.h.segments {
        for s in &seg.sections {
            let at = (s.addr as isize + img.slide) as usize;
            match s.flags & 0xff {
                macho::S_MOD_INIT_FUNC_POINTERS => {
                    for k in 0..s.size as usize / 8 {
                        out.push(unsafe { *((at + k * 8) as *const usize) });
                    }
                }
                macho::S_INIT_FUNC_OFFSETS => {
                    for k in 0..s.size as usize / 4 {
                        out.push(img.base + unsafe { *((at + k * 4) as *const u32) } as usize);
                    }
                }
                _ => {}
            }
        }
    }
    out
}
