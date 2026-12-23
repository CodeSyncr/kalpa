//! What dyld offers libSystem once a program is running: libSystem's
//! dlopen, dlsym, dladdr and _dyld_* functions call these (ADR-A003). The
//! table's layout is shared with anuvad/libsystem/include/anuvad_api.h.

use crate::loader::{self, st};
use crate::macho;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::ffi::c_void;
use core::sync::atomic::{AtomicUsize, Ordering};

pub const VERSION: usize = 2;

#[repr(C)]
pub struct ProgramVars {
    pub mh: usize,
    pub argc: *mut i32,
    pub argv: *mut *const *const u8,
    pub environ: *mut *const *const u8,
    pub progname: *mut *const u8,
}

#[repr(C)]
pub struct DlInfo {
    pub fname: *const u8,
    pub fbase: *mut c_void,
    pub sname: *const u8,
    pub saddr: *mut c_void,
}

#[repr(C)]
pub struct Api {
    pub version: usize,
    pub argc: isize,
    pub argv: *const *const u8,
    pub envp: *const *const u8,
    pub apple: *const *const u8,
    pub main_header: usize,
    pub vars: *const ProgramVars,
    pub dlopen: extern "C" fn(*const u8, i32) -> *mut c_void,
    pub dlsym: extern "C" fn(*mut c_void, *const u8) -> *mut c_void,
    pub dlclose: extern "C" fn(*mut c_void) -> i32,
    pub dlerror: extern "C" fn() -> *const u8,
    pub dladdr: extern "C" fn(*const c_void, *mut DlInfo) -> i32,
    pub image_count: extern "C" fn() -> u32,
    pub image_header: extern "C" fn(u32) -> usize,
    pub image_name: extern "C" fn(u32) -> *const u8,
    pub image_slide: extern "C" fn(u32) -> isize,
    pub add_image_callback: extern "C" fn(extern "C" fn(usize, isize)),
    pub missing_called: extern "C" fn(*const u8) -> !,
    /// The kernel's AT_SECURE: whether the program started set-user-ID or set-group-ID.
    pub secure: isize,
    pub handle_header: extern "C" fn(*mut c_void) -> usize,
    pub objc_register: extern "C" fn(*const ObjcCallbacks),
}

/// _dyld_objc_callbacks_v4 (mach-o/dyld_priv.h): libobjc's map_images,
/// load_images, unmap_image and class-patching functions.
#[repr(C)]
pub struct ObjcCallbacks {
    pub version: usize,
    pub mapped: usize,
    pub init: usize,
    pub unmapped: usize,
    pub patches: usize,
}

/// struct _dyld_objc_notify_mapped_info.
#[repr(C)]
struct ObjcInfo {
    mh: usize,
    path: *const u8,
    /// dyld's handle for the image's sections; libSystem's
    /// _dyld_lookup_section_info reads the header instead.
    location: usize,
    /// dyldObjCRefsOptimized (bit 0) and flags: Anuvad optimizes nothing.
    flags: u32,
}

/// A global block (libclosure's Block_layout), for map_images's
/// mark-image-mutable callback. objc calls it only for images dyld has
/// optimized, which Anuvad never does.
#[repr(C)]
struct GlobalBlock {
    isa: usize,
    flags: i32,
    reserved: i32,
    invoke: extern "C" fn(*const GlobalBlock, u32),
    descriptor: *const BlockDescriptor,
}
#[repr(C)]
struct BlockDescriptor {
    reserved: usize,
    size: usize,
}
const BLOCK_IS_GLOBAL: i32 = 1 << 28;
extern "C" fn mark_mutable(_: *const GlobalBlock, _: u32) {}
static MARK_MUTABLE_DESC: BlockDescriptor = BlockDescriptor { reserved: 0, size: core::mem::size_of::<GlobalBlock>() };
static MARK_MUTABLE: Shared<GlobalBlock> = Shared(UnsafeCell::new(GlobalBlock {
    isa: 0,
    flags: BLOCK_IS_GLOBAL,
    reserved: 0,
    invoke: mark_mutable,
    descriptor: &MARK_MUTABLE_DESC,
}));

#[derive(Clone, Copy)]
struct Objc {
    mapped: extern "C" fn(u32, *const ObjcInfo, *const GlobalBlock),
    init: extern "C" fn(*const ObjcInfo),
}
static OBJC: Shared<Option<Objc>> = Shared(UnsafeCell::new(None));

fn objc_info(i: usize) -> ObjcInfo {
    let img = &st().images[i];
    ObjcInfo { mh: img.base, path: img.path.as_ptr(), location: i + 1, flags: 0 }
}

/// What dyld does in _dyld_objc_register_callbacks: keep the callbacks, then
/// map every Objective-C image already loaded.
extern "C" fn objc_register(cb: *const ObjcCallbacks) {
    let _l = lock();
    let cb = unsafe { &*cb };
    if cb.version != 4 {
        crate::die!("_dyld_objc_register_callbacks: version {} isn't supported", cb.version);
    }
    unsafe {
        *OBJC.0.get() = Some(Objc { mapped: core::mem::transmute(cb.mapped), init: core::mem::transmute(cb.init) });
        let l = st();
        if let Some(a) = (0..l.images.len()).find_map(|i| l.lookup(i, b"__NSConcreteGlobalBlock", 0)) {
            (*MARK_MUTABLE.0.get()).isa = a as usize;
        }
    }
    let all: Vec<usize> = (0..st().images.len()).collect();
    objc_mapped(&all);
}

/// Tells objc about newly loaded images that have Objective-C metadata
/// (map_images), with their __DATA_CONST writable while it runs.
pub fn objc_mapped(images: &[usize]) {
    let Some(o) = (unsafe { *OBJC.0.get() }) else { return };
    let l = st();
    let objc: Vec<usize> = images.iter().copied().filter(|&i| l.images[i].h.has_objc()).collect();
    if objc.is_empty() {
        return;
    }
    let infos: Vec<ObjcInfo> = objc.iter().map(|&i| objc_info(i)).collect();
    for &i in &objc {
        l.protect_after_fixups(i, true);
    }
    (o.mapped)(infos.len() as u32, infos.as_ptr(), MARK_MUTABLE.0.get());
    for &i in &objc {
        st().protect_after_fixups(i, false);
    }
}

/// Before an image's initializers: objc runs its +load methods (load_images).
pub fn objc_init(i: usize) {
    let Some(o) = (unsafe { *OBJC.0.get() }) else { return };
    if !st().images[i].h.has_objc() {
        return;
    }
    let info = objc_info(i);
    (o.init)(&info);
}

unsafe impl Sync for Api {}

/// One thread at a time in the loader; the same thread may come back in
/// (an initializer that dlopen runs may call dlsym).
struct Lock {
    owner: AtomicUsize,
    depth: UnsafeCell<usize>,
}
unsafe impl Sync for Lock {}
static LOCK: Lock = Lock { owner: AtomicUsize::new(0), depth: UnsafeCell::new(0) };

struct Held;
fn lock() -> Held {
    let me = crate::sys::gettid();
    if LOCK.owner.load(Ordering::Acquire) != me {
        while LOCK.owner.compare_exchange_weak(0, me, Ordering::Acquire, Ordering::Relaxed).is_err() {
            core::hint::spin_loop();
        }
    }
    unsafe { *LOCK.depth.get() += 1 };
    Held
}
impl Drop for Held {
    fn drop(&mut self) {
        unsafe {
            *LOCK.depth.get() -= 1;
            if *LOCK.depth.get() == 0 {
                LOCK.owner.store(0, Ordering::Release);
            }
        }
    }
}

struct Shared<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Shared<T> {}
static ERROR: Shared<Vec<u8>> = Shared(UnsafeCell::new(Vec::new()));
static ERROR_SET: Shared<bool> = Shared(UnsafeCell::new(false));
static CALLBACKS: Shared<Vec<extern "C" fn(usize, isize)>> = Shared(UnsafeCell::new(Vec::new()));

fn set_error(msg: &[u8]) {
    unsafe {
        let e = &mut *ERROR.0.get();
        e.clear();
        e.extend_from_slice(msg);
        e.push(0);
        *ERROR_SET.0.get() = true;
    }
}

unsafe fn c_bytes<'a>(p: *const u8) -> &'a [u8] {
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    core::slice::from_raw_parts(p, n)
}

const RTLD_NEXT: isize = -1;
const RTLD_DEFAULT: isize = -2;
const RTLD_SELF: isize = -3;
const RTLD_MAIN_ONLY: isize = -5;
const RTLD_NOLOAD: i32 = 0x10;

fn handle(i: usize) -> *mut c_void {
    ((i + 1) << 4) as *mut c_void
}
fn from_handle(h: *mut c_void) -> Option<usize> {
    let v = h as usize;
    if v & 0xf != 0 || v == 0 {
        return None;
    }
    let i = (v >> 4) - 1;
    (i < st().images.len()).then_some(i)
}

extern "C" fn dlopen(path: *const u8, mode: i32) -> *mut c_void {
    let _l = lock();
    let l = st();
    if path.is_null() {
        return handle(l.main);
    }
    let name = unsafe { c_bytes(path) };
    let before = l.images.len();
    if mode & RTLD_NOLOAD != 0 {
        return match l.images.iter().position(|i| i.path() == name || i.id() == name) {
            Some(i) => handle(i),
            None => core::ptr::null_mut(),
        };
    }
    let idx = match l.load(name, Some(l.main)) {
        Ok(i) => i,
        Err(e) => {
            let mut m = b"dlopen(".to_vec();
            m.extend_from_slice(name);
            m.extend_from_slice(b"): tried: ");
            m.extend_from_slice(&e.why);
            set_error(&m);
            return core::ptr::null_mut();
        }
    };
    l.fixup_all();
    if !l.missing.is_empty() && !l.trap {
        let m = &l.missing[0];
        let mut msg = b"dlopen(".to_vec();
        msg.extend_from_slice(name);
        msg.extend_from_slice(b"): symbol not found: ");
        msg.extend_from_slice(&m.symbol);
        set_error(&msg);
        l.missing.clear();
        return core::ptr::null_mut();
    }
    for i in before..l.images.len() {
        notify(i);
    }
    let added: Vec<usize> = (before..l.images.len()).collect();
    objc_mapped(&added);
    crate::run_initializers(idx);
    handle(idx)
}

fn find(i: usize, name: &[u8]) -> Option<u64> {
    st().lookup(i, name, 0)
}

extern "C" fn dlsym(h: *mut c_void, sym: *const u8) -> *mut c_void {
    let _l = lock();
    let l = st();
    let mut name = b"_".to_vec();
    name.extend_from_slice(unsafe { c_bytes(sym) });
    let found = match h as isize {
        RTLD_DEFAULT | RTLD_NEXT | RTLD_SELF => (0..l.images.len()).find_map(|i| find(i, &name)),
        RTLD_MAIN_ONLY => find(l.main, &name),
        _ => match from_handle(h) {
            Some(i) => find(i, &name),
            None => {
                set_error(b"dlsym: not a handle dlopen returned");
                return core::ptr::null_mut();
            }
        },
    };
    match found {
        Some(a) => a as *mut c_void,
        None => {
            let mut m = b"dlsym: symbol not found: ".to_vec();
            m.extend_from_slice(&name[1..]);
            set_error(&m);
            core::ptr::null_mut()
        }
    }
}

extern "C" fn dlclose(_: *mut c_void) -> i32 {
    // Like macOS for most images, nothing is ever unloaded.
    0
}

extern "C" fn dlerror() -> *const u8 {
    unsafe {
        if !*ERROR_SET.0.get() {
            return core::ptr::null();
        }
        *ERROR_SET.0.get() = false;
        (*ERROR.0.get()).as_ptr()
    }
}

/// The image holding `addr` and the nearest exported symbol at or below it.
extern "C" fn dladdr(addr: *const c_void, info: *mut DlInfo) -> i32 {
    let _l = lock();
    let l = st();
    let a = addr as usize;
    let Some(i) = l.image_at(a) else { return 0 };
    let img = &l.images[i];
    let mut best: Option<(u64, Vec<u8>)> = None;
    if let Some(r) = img.h.exports {
        let trie = &img.file[r.off as usize..(r.off + r.size) as usize];
        let mut budget = trie.len();
        walk(trie, 0, &mut Vec::new(), &mut budget, &mut |name, off| {
            let s = img.base as u64 + off;
            if s <= a as u64 && best.as_ref().map_or(true, |b| s > b.0) {
                best = Some((s, name.to_vec()));
            }
        });
    }
    unsafe {
        (*info).fname = img.path.as_ptr();
        (*info).fbase = img.base as *mut c_void;
        match best {
            Some((s, mut name)) => {
                name.push(0);
                let n = name.leak();
                (*info).sname = n.as_ptr().add(if n.first() == Some(&b'_') { 1 } else { 0 });
                (*info).saddr = s as *mut c_void;
            }
            None => {
                (*info).sname = core::ptr::null();
                (*info).saddr = core::ptr::null_mut();
            }
        }
    }
    1
}

/// Every regular symbol in an export trie, with its offset. Apple's newer
/// linker puts children before their parents, so nodes come in any order;
/// `budget` (one visit per byte of trie) is what stops a looping trie.
fn walk(t: &[u8], node: usize, prefix: &mut Vec<u8>, budget: &mut usize, f: &mut dyn FnMut(&[u8], u64)) {
    if prefix.len() > 4096 || *budget == 0 {
        return;
    }
    *budget -= 1;
    let mut p = node;
    let Some(term) = macho::uleb(t, &mut p) else { return };
    if term != 0 {
        let mut q = p;
        if let Some(flags) = macho::uleb(t, &mut q) {
            if flags & 0x08 == 0 && flags & 3 == 0 {
                if let Some(off) = macho::uleb(t, &mut q) {
                    f(prefix, off);
                }
            }
        }
    }
    let mut c = p + term as usize;
    let Some(&n) = t.get(c) else { return };
    c += 1;
    for _ in 0..n {
        let edge = macho::cstr(t, c);
        c += edge.len() + 1;
        let Some(child) = macho::uleb(t, &mut c) else { return };
        if edge.is_empty() || child as usize >= t.len() {
            return;
        }
        let len = prefix.len();
        prefix.extend_from_slice(edge);
        walk(t, child as usize, prefix, budget, f);
        prefix.truncate(len);
    }
}

extern "C" fn image_count() -> u32 {
    let _l = lock();
    st().images.len() as u32
}
extern "C" fn image_header(i: u32) -> usize {
    let _l = lock();
    st().images.get(i as usize).map_or(0, |img| img.base)
}
extern "C" fn image_name(i: u32) -> *const u8 {
    let _l = lock();
    st().images.get(i as usize).map_or(core::ptr::null(), |img| img.path.as_ptr())
}
extern "C" fn image_slide(i: u32) -> isize {
    let _l = lock();
    st().images.get(i as usize).map_or(0, |img| img.slide)
}

/// Like _dyld_register_func_for_add_image: called now for every image, and for each one loaded later.
extern "C" fn add_image_callback(f: extern "C" fn(usize, isize)) {
    let (now, _l) = {
        let l = lock();
        unsafe { (*CALLBACKS.0.get()).push(f) };
        let now: Vec<(usize, isize)> = st().images.iter().map(|i| (i.base, i.slide)).collect();
        (now, l)
    };
    for (base, slide) in now {
        f(base, slide);
    }
}

fn notify(i: usize) {
    let img = &st().images[i];
    let (base, slide) = (img.base, img.slide);
    let cbs: Vec<_> = unsafe { (*CALLBACKS.0.get()).clone() };
    for f in cbs {
        f(base, slide);
    }
}

/// The header of the image a dlopen handle stands for (_dyld_get_dlopen_image_header).
extern "C" fn handle_header(h: *mut c_void) -> usize {
    let _l = lock();
    match h as isize {
        RTLD_DEFAULT | RTLD_NEXT | RTLD_SELF | RTLD_MAIN_ONLY => st().images[st().main].base,
        _ => from_handle(h).map_or(0, |i| st().images[i].base),
    }
}

pub extern "C" fn missing_called(name: *const u8) -> ! {
    let name = unsafe { c_bytes(name) };
    crate::die!("the program called {}, a macOS function Anuvad doesn't have yet", crate::out::Show(name));
}

static TABLE: Shared<Option<Api>> = Shared(UnsafeCell::new(None));

pub fn table(argc: isize, argv: *const *const u8, envp: *const *const u8, apple: *const *const u8, vars: *const ProgramVars, secure: bool) -> *const Api {
    let l = loader::st();
    unsafe {
        *TABLE.0.get() = Some(Api {
            version: VERSION,
            argc,
            argv,
            envp,
            apple,
            main_header: l.images[l.main].base,
            vars,
            dlopen,
            dlsym,
            dlclose,
            dlerror,
            dladdr,
            image_count,
            image_header,
            image_name,
            image_slide,
            add_image_callback,
            missing_called,
            secure: secure as isize,
            handle_header,
            objc_register,
        });
        (*TABLE.0.get()).as_ref().unwrap() as *const Api
    }
}
