use std::io;

fn refused(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(libc::EPERM | libc::EACCES))
}

#[cfg(any(not(target_os = "macos"), test))]
fn classify<T>(e: io::Error) -> io::Result<Option<T>> {
    if refused(&e) {
        Err(e)
    } else {
        Ok(None)
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) use leftover_linux::{args, opened, pids};
#[cfg(target_os = "macos")]
pub(super) use leftover_macos::{args, opened, pids};

#[cfg(target_os = "macos")]
mod leftover_macos {
    use std::io;

    /// Upper bounds on kernel list growth before doubling, well above `kern.maxproc` / `RLIMIT_NOFILE`.
    /// Decimal literals (not shifts) so Linux `cargo-mutants` sees zero uncompiled macOS shift mutants.
    const MAX_PIDS: usize = 1_048_576;
    const MAX_FDS: usize = 1_048_576;
    const MAX_ARGS: usize = 4_194_304;
    /// Retries when a process `exec`s into longer arguments between the sizing and reading `sysctl` calls.
    const ARGS_TRIES: usize = 3;

    pub(in super::super) fn pids() -> io::Result<Vec<u32>> {
        // `sys/proc_info.h`'s, which libc does not name.
        const PROC_UID_ONLY: u32 = 4;
        // SAFETY: geteuid has no failure and touches no memory.
        let uid = unsafe { libc::geteuid() };
        let size = std::mem::size_of::<libc::pid_t>();
        let no_pids = || {
            let e = io::Error::last_os_error();
            if super::refused(&e) {
                return e;
            }
            io::Error::other(format!(
                "proc_listpids listed no process of uid {uid}, this one's own"
            ))
        };
        clear();
        // SAFETY: with no buffer the kernel answers how many bytes a list of every process on the Mac and 20 more
        // takes (xnu's `proc_listpids`), which the user's own list fits.
        let need = unsafe { libc::proc_listpids(PROC_UID_ONLY, uid, std::ptr::null_mut(), 0) };
        let need = usize::try_from(need).map_err(|_| io::Error::last_os_error())?;
        if need == 0 {
            return Err(no_pids());
        }
        let mut pids: Vec<libc::pid_t> = vec![0; (need / size + 1).min(MAX_PIDS)];
        // A list that fills its buffer may have been cut short: asked again in one twice its size, until it does not.
        let n = loop {
            let cap = libc::c_int::try_from(pids.len() * size).map_err(io::Error::other)?;
            clear();
            // SAFETY: the kernel writes at most `cap` bytes into `pids`, which holds that many.
            let n =
                unsafe { libc::proc_listpids(PROC_UID_ONLY, uid, pids.as_mut_ptr().cast(), cap) };
            let n = usize::try_from(n).map_err(|_| io::Error::last_os_error())?;
            if n / size < pids.len() {
                break n;
            }
            if pids.len() >= MAX_PIDS {
                return Err(io::Error::other(format!(
                    "proc_listpids exceeded {MAX_PIDS} processes for uid {uid}"
                )));
            }
            pids.resize((pids.len() * 2).min(MAX_PIDS), 0);
        };
        if n == 0 {
            return Err(no_pids());
        }
        pids.truncate(n / size);
        Ok(pids
            .into_iter()
            .filter_map(|p| u32::try_from(p).ok())
            .filter(|&p| p > 1)
            .collect())
    }

    /// `pid`'s arguments, NUL-separated, from `sysctl` `kern.procargs2`. Retries if the process `exec`s into longer
    /// arguments between the sizing and reading calls (macOS returns 0 with truncated bytes, or `ENOMEM`). Under
    /// Seatbelt/MACF `kern.procargs2` can answer `EPERM` for a zombie or exited same-uid pid; `gone_or_zombie` rules
    /// those out before propagating a refusal.
    pub(in super::super) fn args(pid: u32) -> io::Result<Option<Vec<u8>>> {
        let Ok(pid) = libc::c_int::try_from(pid) else {
            return Ok(None);
        };
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        for attempt in 0..ARGS_TRIES {
            let mut len: libc::size_t = 0;
            // SAFETY: with no buffer sysctl only writes into `len` the size the answer takes.
            let asked = unsafe {
                libc::sysctl(
                    mib.as_mut_ptr(),
                    3,
                    std::ptr::null_mut(),
                    &mut len,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if asked != 0 {
                return args_err(pid, io::Error::last_os_error());
            }
            if len == 0 {
                return Ok(None);
            }
            let cap = len.saturating_add(4096).min(MAX_ARGS);
            let mut buf = vec![0u8; cap];
            let mut got = cap;
            // SAFETY: sysctl writes at most `got` bytes into `buf`, which holds that many, and the length it wrote into
            // `got`; no new value is given.
            let read = unsafe {
                libc::sysctl(
                    mib.as_mut_ptr(),
                    3,
                    buf.as_mut_ptr().cast(),
                    &mut got,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if read != 0 {
                let e = io::Error::last_os_error();
                if e.raw_os_error() == Some(libc::ENOMEM) {
                    if attempt + 1 < ARGS_TRIES {
                        continue;
                    }
                    return Err(e);
                }
                return args_err(pid, e);
            }
            let used = got.min(buf.len());
            if let Some(parsed) = super::argv(&buf[..used]) {
                return Ok(Some(parsed));
            }
            if got >= cap {
                if attempt + 1 < ARGS_TRIES {
                    continue;
                }
                return Err(io::Error::other(format!(
                    "sysctl(KERN_PROCARGS2, {pid}) truncated past {cap} bytes"
                )));
            }
            return Ok(None);
        }
        Ok(None)
    }

    fn args_err(pid: libc::c_int, e: io::Error) -> io::Result<Option<Vec<u8>>> {
        if super::refused(&e) && !gone_or_zombie(pid) {
            return Err(e);
        }
        Ok(None)
    }

    fn gone_or_zombie(pid: libc::c_int) -> bool {
        // SAFETY: proc_bsdinfo is plain integers/bytes, valid at zero.
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let Ok(want) = libc::c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>()) else {
            return false;
        };
        clear();
        // SAFETY: proc_pidinfo writes at most `want` bytes into `info`, which is that size.
        let wrote = unsafe {
            libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), want)
        };
        if wrote <= 0 {
            return io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        }
        info.pbi_status == libc::SZOMB
    }

    /// Clears this thread's errno before a call that answers 0 both when it fails and when it has nothing to list
    /// (libproc's `proc_listpids` and `proc_pidinfo`), so `answer` never reads an earlier call's.
    fn clear() {
        // SAFETY: `__error` returns this thread's errno, which this thread may write.
        unsafe { *libc::__error() = 0 };
    }

    fn answer<T>(pid: libc::c_int) -> io::Result<Option<T>> {
        let e = io::Error::last_os_error();
        if super::refused(&e) && !gone_or_zombie(pid) {
            return Err(e);
        }
        Ok(None)
    }

    /// `sys/proc_info.h`'s `vnode_fdinfowithpath`, which libc does not name: its `proc_fileinfo` (24 bytes), then the
    /// vnode and its path, 1,200 bytes in all, the path at 176; the test of `opened` reads a file of its own through
    /// it.
    #[repr(C)]
    struct FdPath {
        file: [u64; 3],
        vnode: libc::vnode_info_path,
    }

    /// `proc_pidfdinfo`'s flavor for `FdPath`.
    const PROC_PIDFDVNODEPATHINFO: libc::c_int = 2;

    pub(in super::super) fn opened(pid: u32) -> io::Result<Vec<Vec<u8>>> {
        let Ok(pid) = libc::c_int::try_from(pid) else {
            return Ok(Vec::new());
        };
        let size = std::mem::size_of::<libc::proc_fdinfo>();
        clear();
        // SAFETY: with no buffer the kernel answers how many bytes the list of `pid`'s descriptors takes, and 20 more.
        let need =
            unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
        let Some(need) = usize::try_from(need).ok().filter(|&n| n > 0) else {
            return Ok(answer(pid)?.unwrap_or_default());
        };
        let blank = libc::proc_fdinfo {
            proc_fd: 0,
            proc_fdtype: 0,
        };
        let mut fds = vec![blank; (need / size + 1).min(MAX_FDS)];
        let got = loop {
            let cap = libc::c_int::try_from(fds.len() * size).map_err(io::Error::other)?;
            clear();
            // SAFETY: the kernel writes at most `cap` bytes into `fds`, which holds that many.
            let got = unsafe {
                libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, fds.as_mut_ptr().cast(), cap)
            };
            let Some(got) = usize::try_from(got).ok().filter(|&n| n > 0) else {
                return Ok(answer(pid)?.unwrap_or_default());
            };
            if got / size < fds.len() {
                break got;
            }
            if fds.len() >= MAX_FDS {
                return Err(io::Error::other(format!(
                    "proc_pidinfo exceeded {MAX_FDS} descriptors for pid {pid}"
                )));
            }
            fds.resize((fds.len() * 2).min(MAX_FDS), blank);
        };
        fds.truncate(got / size);
        let want =
            libc::c_int::try_from(std::mem::size_of::<FdPath>()).map_err(io::Error::other)?;
        let mut paths = Vec::new();
        for fd in fds
            .iter()
            .filter(|f| f.proc_fdtype == libc::PROX_FDTYPE_VNODE as u32)
        {
            // SAFETY: an all-zero `FdPath` is integers and bytes, each valid at zero.
            let mut info: FdPath = unsafe { std::mem::zeroed() };
            // SAFETY: the kernel writes at most `want` bytes into `info`, which is that size.
            let wrote = unsafe {
                libc::proc_pidfdinfo(
                    pid,
                    fd.proc_fd,
                    PROC_PIDFDVNODEPATHINFO,
                    (&raw mut info).cast(),
                    want,
                )
            };
            if wrote != want {
                // Once `PROC_PIDLISTFDS` succeeded, a single revoked PTY or special vnode fd can answer `EPERM`; skip
                // that fd rather than failing every build for the user.
                continue;
            }
            let path = info
                .vnode
                .vip_path
                .iter()
                .flatten()
                .map(|c| c.to_ne_bytes()[0]);
            paths.push(path.take_while(|&b| b != 0).collect());
        }
        Ok(paths)
    }
}

/// `kern.procargs2`'s arguments: the count first, as an int; past the executable's path and its NUL padding, that
/// many NUL-ended strings, NUL-joined. None when the bytes hold fewer than the count says or a trailing string was
/// truncated without its NUL terminator.
#[cfg(any(target_os = "macos", test))]
fn argv(buf: &[u8]) -> Option<Vec<u8>> {
    let count = usize::try_from(i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?)).ok()?;
    let rest = buf.get(4..)?;
    let path = rest.iter().position(|&b| b == 0)?;
    let rest = &rest[path..];
    let start = rest.iter().position(|&b| b != 0)?;
    let mut out = Vec::new();
    let mut parts = rest[start..].split(|&b| b == 0);
    for _ in 0..count {
        out.extend_from_slice(parts.next()?);
        out.push(0);
    }
    // `split(0)` yields a trailing slice after the final NUL; its absence means the last argument was cut off.
    parts.next()?;
    Some(out)
}

#[cfg(not(target_os = "macos"))]
mod leftover_linux {
    use std::fs;
    use std::io;
    use std::os::unix::fs::MetadataExt;

    pub(in super::super) fn pids() -> io::Result<Vec<u32>> {
        // SAFETY: geteuid has no failure and touches no memory.
        let uid = unsafe { libc::geteuid() };
        let mut out = Vec::new();
        for e in fs::read_dir("/proc")? {
            let e = e?;
            let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
                continue;
            };
            if e.metadata().is_ok_and(|m| m.uid() == uid) {
                out.push(pid);
            }
        }
        if out.is_empty() {
            return Err(io::Error::other(format!(
                "/proc listed no process of uid {uid}, this one's own"
            )));
        }
        Ok(out)
    }

    /// `/proc/<pid>/cmdline`: the arguments, each NUL-ended. None for a process gone or a zombie (an empty file); an
    /// error when the kernel refuses.
    pub(in super::super) fn args(pid: u32) -> io::Result<Option<Vec<u8>>> {
        match fs::read(format!("/proc/{pid}/cmdline")) {
            Ok(a) => Ok(Some(a).filter(|a| !a.is_empty())),
            Err(e) => super::classify(e),
        }
    }

    pub(in super::super) fn opened(pid: u32) -> io::Result<Vec<Vec<u8>>> {
        let fds = match fs::read_dir(format!("/proc/{pid}/fd")) {
            Ok(fds) => fds,
            Err(e) => return Ok(super::classify::<Vec<Vec<u8>>>(e)?.unwrap_or_default()),
        };
        Ok(fds
            .flatten()
            .filter_map(|fd| fs::read_link(fd.path()).ok())
            .map(|p| p.into_os_string().into_encoded_bytes())
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn the_arguments_are_read_past_the_executables_path_and_its_padding_and_stop_before_the_environment(
    ) {
        let mut buf = 2i32.to_ne_bytes().to_vec();
        buf.extend_from_slice(b"/usr/bin/clang\0\0\0\0clang\0-o/t/Build/x.o\0HOME=/t/Build/\0");
        assert_eq!(argv(&buf).as_deref(), Some(&b"clang\0-o/t/Build/x.o\0"[..]));
        let mut short = 3i32.to_ne_bytes().to_vec();
        short.extend_from_slice(b"/bin/sh\0sh\0");
        assert_eq!(argv(&short), None);
        let mut truncated = 2i32.to_ne_bytes().to_vec();
        truncated.extend_from_slice(b"/usr/bin/clang\0\0clang\0-o/t/Bu");
        assert_eq!(argv(&truncated), None, "truncated final argument");
        assert_eq!(argv(b"\x01\0"), None);
    }

    #[test]
    fn a_permission_refusal_is_an_error_and_a_gone_process_is_none() {
        for code in [libc::EPERM, libc::EACCES] {
            let err = io::Error::from_raw_os_error(code);
            assert!(refused(&err));
            assert!(classify::<()>(err).is_err());
        }
        for code in [libc::ENOENT, libc::ESRCH, libc::EINVAL] {
            let err = io::Error::from_raw_os_error(code);
            assert!(!refused(&err));
            assert_eq!(classify::<()>(err).unwrap(), None);
        }
    }

    #[test]
    fn a_processes_open_file_is_listed_by_its_path() {
        let dir = crate::tests::scratch("leftover-opened");
        let path = std::fs::canonicalize(&dir).unwrap().join("build.db");
        let _open = std::fs::File::create(&path).unwrap();
        let opened = opened(std::process::id()).unwrap();
        let want = path.as_os_str().as_bytes();
        assert!(
            opened.iter().any(|p| p == want),
            "{} not in {} paths",
            path.display(),
            opened.len()
        );
    }
}
