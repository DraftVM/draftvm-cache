//! The tests' libc calls with no safe wrapper, kept apart.

use std::ffi::CString;
use std::net::TcpStream;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Makes the close of `s` a reset (RST) rather than an orderly end: `SO_LINGER` on with a time of 0 (`setsockopt(2)`,
/// the same on Linux and macOS). The server closes it once the handler returns.
pub fn reset_on_close(s: &TcpStream) {
    let l = libc::linger {
        l_onoff: 1,
        l_linger: 0,
    };
    // SAFETY: setsockopt reads `size_of::<linger>()` bytes from `l`, a local, on a socket open for the call.
    let set = unsafe {
        libc::setsockopt(
            s.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_LINGER,
            (&l as *const libc::linger).cast(),
            std::mem::size_of::<libc::linger>() as libc::socklen_t,
        )
    };
    assert_eq!(set, 0, "SO_LINGER: {}", std::io::Error::last_os_error());
}

/// A FIFO at `path`, made by mkfifo(2) itself, no process spawned.
pub fn mkfifo(path: &Path) {
    let c = CString::new(path.as_os_str().as_bytes()).expect("a path");
    // SAFETY: mkfifo(2) reads the NUL-terminated path and touches no other memory.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0, "mkfifo");
}
