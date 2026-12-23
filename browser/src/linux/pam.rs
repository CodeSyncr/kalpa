//! "Confirm it's you" on Kalpa (ADR-0028): the account's password, checked
//! by PAM's "kalpa-browser" service. The check runs in a child process
//! (`kalpa-browser --check-password`, the password on its standard input):
//! PAM's modules load there, not in the browser, and the browser doesn't
//! wait on pam_unix's pause after a wrong password. As the browser isn't
//! root, pam_unix asks unix_chkpwd (setuid), which checks only the calling
//! user's own password.
//!
//! libpam is opened when needed (dlopen), so the browser builds and runs
//! without it, and then can't verify anyone.

use super::{ffi, post, Ev};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::process::{Child, ChildStdout, Command, Stdio};

const SERVICE: &str = "kalpa-browser";
const LIBPAM: &str = "libpam.so.0";

const PAM_SUCCESS: c_int = 0;
const PAM_BUF_ERR: c_int = 5;
const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_PROMPT_ECHO_ON: c_int = 2;

#[repr(C)]
struct PamMessage {
    msg_style: c_int,
    msg: *const c_char,
}

#[repr(C)]
struct PamResponse {
    resp: *mut c_char,
    resp_retcode: c_int,
}

type Conv = extern "C" fn(c_int, *mut *const PamMessage, *mut *mut PamResponse, *mut c_void) -> c_int;

#[repr(C)]
struct PamConv {
    conv: Conv,
    appdata_ptr: *mut c_void,
}

type PamStart = unsafe extern "C" fn(*const c_char, *const c_char, *const PamConv, *mut *mut c_void) -> c_int;
type PamCall = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;

/// Whether this system can check the user's password: libpam, and the
/// browser's PAM service.
pub(crate) fn available() -> bool {
    let service = ["/etc/pam.d", "/usr/lib/pam.d"].iter().any(|d| std::path::Path::new(d).join(SERVICE).exists());
    service && libpam().is_some()
}

fn libpam() -> Option<*mut c_void> {
    let name = CString::new(LIBPAM).ok()?;
    let lib = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    (!lib.is_null()).then_some(lib)
}

unsafe fn sym<T: Copy>(lib: *mut c_void, name: &str) -> Option<T> {
    let n = CString::new(name).ok()?;
    let p = unsafe { libc::dlsym(lib, n.as_ptr()) };
    (!p.is_null()).then(|| unsafe { std::mem::transmute_copy::<*mut c_void, T>(&p) })
}

/// PAM's questions: the password for every hidden one (and any shown one).
extern "C" fn conversation(n: c_int, msgs: *mut *const PamMessage, out: *mut *mut PamResponse, data: *mut c_void) -> c_int {
    if n <= 0 || msgs.is_null() || out.is_null() {
        return PAM_BUF_ERR;
    }
    let password = unsafe { &*(data as *const CString) };
    let replies = unsafe { libc::calloc(n as usize, std::mem::size_of::<PamResponse>()) } as *mut PamResponse;
    if replies.is_null() {
        return PAM_BUF_ERR;
    }
    for i in 0..n as usize {
        // Linux-PAM passes an array of pointers to messages.
        let m = unsafe { *msgs.add(i) };
        let style = unsafe { m.as_ref() }.map(|m| m.msg_style).unwrap_or(0);
        if style == PAM_PROMPT_ECHO_OFF || style == PAM_PROMPT_ECHO_ON {
            unsafe { (*replies.add(i)).resp = libc::strdup(password.as_ptr()) };
        }
    }
    unsafe { *out = replies };
    PAM_SUCCESS
}

/// The user running the browser.
fn user() -> Option<CString> {
    let pw = unsafe { libc::getpwuid(libc::getuid()) };
    let name = unsafe { pw.as_ref() }.map(|p| p.pw_name)?;
    (!name.is_null()).then(|| unsafe { CStr::from_ptr(name) }.to_owned())
}

/// `kalpa-browser --check-password`: the password on standard input; the
/// exit status says whether it is the user's (0) or not (1).
pub fn check_from_stdin() -> i32 {
    let mut buf = Vec::new();
    let _ = std::io::stdin().take(4096).read_to_end(&mut buf);
    let ok = CString::new(buf).ok().is_some_and(|p| check(&p));
    if ok {
        0
    } else {
        1
    }
}

fn check(password: &CString) -> bool {
    let (Some(lib), Some(user), Ok(service)) = (libpam(), user(), CString::new(SERVICE)) else { return false };
    unsafe {
        let (Some(start), Some(auth), Some(acct), Some(end)) = (
            sym::<PamStart>(lib, "pam_start"),
            sym::<PamCall>(lib, "pam_authenticate"),
            sym::<PamCall>(lib, "pam_acct_mgmt"),
            sym::<PamCall>(lib, "pam_end"),
        ) else {
            return false;
        };
        let conv = PamConv { conv: conversation, appdata_ptr: password as *const CString as *mut c_void };
        let mut h: *mut c_void = std::ptr::null_mut();
        if start(service.as_ptr(), user.as_ptr(), &conv, &mut h) != PAM_SUCCESS {
            return false;
        }
        let mut status = auth(h, 0);
        if status == PAM_SUCCESS {
            status = acct(h, 0);
        }
        end(h, status);
        status == PAM_SUCCESS
    }
}

// --------------------------------------------------- from the browser

/// A password being checked for passkey request `req`.
struct Checking {
    req: u64,
    account: usize,
    child: Child,
    out: ChildStdout,
    watch: u32,
}

thread_local! {
    static CHECKS: std::cell::RefCell<std::collections::HashMap<RawFd, Checking>> = Default::default();
}

/// Checks `password` in a child process; Ev::PasswordChecked says how it went.
pub(crate) fn check_async(req: u64, account: usize, password: &str) {
    let failed = || post(Ev::PasswordChecked { req, account, ok: false });
    let Ok(exe) = std::env::current_exe() else { return failed() };
    let spawned = Command::new(exe).arg("--check-password").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let Ok(mut child) = spawned else { return failed() };
    if let Some(mut stdin) = child.stdin.take() {
        // Far less than a pipe holds: this doesn't block.
        let _ = stdin.write_all(password.as_bytes());
    }
    let Some(out) = child.stdout.take() else {
        let _ = child.kill();
        return failed();
    };
    let fd = out.as_raw_fd();
    let watch = unsafe { ffi::kalpa_loop_watch_fd(fd, on_checked, fd as usize as *mut c_void) };
    CHECKS.with(|c| c.borrow_mut().insert(fd, Checking { req, account, child, out, watch }));
}

/// The checker closed its output: it has exited.
extern "C" fn on_checked(data: *mut c_void) {
    let fd = data as usize as RawFd;
    let done = CHECKS.with(|c| {
        let mut c = c.borrow_mut();
        let k = c.get_mut(&fd)?;
        let mut buf = [0u8; 64];
        match k.out.read(&mut buf) {
            Ok(n) if n > 0 => None,
            _ => c.remove(&fd),
        }
    });
    let Some(mut k) = done else { return };
    unsafe { ffi::kalpa_loop_cancel(k.watch) };
    let ok = k.child.wait().is_ok_and(|s| s.success());
    post(Ev::PasswordChecked { req: k.req, account: k.account, ok });
    super::wake();
}
