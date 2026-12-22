//! The one reader of a secret on the Mac.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

/// The token in `path`: refused when the file is not a regular file, belongs to another user, its group or others may
/// read or write it (1.16: mode 0600, or stricter), an ACL entry opens it to anyone (`chmod +a`, which the mode bits do
/// not show), or it is not one token on one line. Each refusal names the path, never the bytes.
pub fn token(path: &Path) -> Result<String, String> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    // Non-blocking: a fifo opens at once, never waiting for a writer (which would hold the `cas` service before it
    // serves), and is then refused as no file.
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map_err(failed)?;
    let meta = f.metadata().map_err(failed)?;
    if !meta.is_file() {
        return Err(format!("{} is not a file", path.display()));
    }
    let mode = meta.permissions().mode();
    if mode & 0o077 != 0 {
        return Err(format!(
            "{} is mode {:o}: a token file is 0600",
            path.display(),
            mode & 0o777
        ));
    }
    if acl::has_entry(&f).map_err(failed)? {
        return Err(format!(
            "{} has an ACL entry: a token file is 0600 with none",
            path.display()
        ));
    }
    // SAFETY: getuid takes nothing and cannot fail.
    let me = unsafe { libc::getuid() };
    if meta.uid() != me {
        return Err(format!(
            "{} is owned by uid {}, not this user's",
            path.display(),
            meta.uid()
        ));
    }
    let mut t = String::new();
    f.take(TOKEN_MAX + 1)
        .read_to_string(&mut t)
        .map_err(failed)?;
    if t.len() as u64 > TOKEN_MAX {
        return Err(format!(
            "{} is over {TOKEN_MAX} bytes: no token",
            path.display()
        ));
    }
    let t = t.trim();
    if t.is_empty() {
        return Err(format!("{} is empty", path.display()));
    }
    if t.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("{} is not one token on one line", path.display()));
    }
    Ok(t.to_string())
}

/// A bearer is tens of bytes; a file past this is not one.
const TOKEN_MAX: u64 = 4096;

/// The open file's extended ACL (macOS's `ACL_TYPE_EXTENDED`), read through its descriptor, so nothing swaps in between.
#[cfg(target_os = "macos")]
mod acl {
    use std::os::fd::AsRawFd;

    const ACL_TYPE_EXTENDED: libc::c_int = 0x0000_0100;
    const ACL_FIRST_ENTRY: libc::c_int = 0;

    extern "C" {
        fn acl_get_fd_np(fd: libc::c_int, ty: libc::c_int) -> *mut libc::c_void;
        fn acl_get_entry(
            acl: *mut libc::c_void,
            id: libc::c_int,
            entry: *mut *mut libc::c_void,
        ) -> libc::c_int;
        fn acl_free(obj: *mut libc::c_void) -> libc::c_int;
    }

    /// Whether the file's ACL holds an entry; a file with no ACL is `ENOENT` (acl(3)).
    pub(super) fn has_entry(f: &std::fs::File) -> std::io::Result<bool> {
        // SAFETY: the descriptor is the open file's, alive for the call; the call allocates what it returns or none.
        let acl = unsafe { acl_get_fd_np(f.as_raw_fd(), ACL_TYPE_EXTENDED) };
        if acl.is_null() {
            let e = std::io::Error::last_os_error();
            return match e.raw_os_error() {
                Some(libc::ENOENT) => Ok(false),
                _ => Err(e),
            };
        }
        let mut entry = std::ptr::null_mut();
        // SAFETY: `acl` is the live ACL the call above returned, and `entry` a writable pointer it fills or leaves.
        let first = unsafe { acl_get_entry(acl, ACL_FIRST_ENTRY, &mut entry) };
        // SAFETY: `acl` came from `acl_get_fd_np` and is freed once, here.
        unsafe { acl_free(acl) };
        Ok(first == 0)
    }
}

/// Off macOS the token's files are the tests' and CI's: no ACL is read.
#[cfg(not(target_os = "macos"))]
mod acl {
    pub(super) fn has_entry(_: &std::fs::File) -> std::io::Result<bool> {
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of this test's own, removed on drop.
    struct Dir(std::path::PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("dvw-token-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            Dir(d)
        }

        /// A file holding `body` at `mode`.
        fn file(&self, body: &str, mode: u32) -> std::path::PathBuf {
            let f = self.0.join("token");
            fs::write(&f, body).unwrap();
            fs::set_permissions(&f, fs::Permissions::from_mode(mode)).unwrap();
            f
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_token_of_exactly_the_bound_is_read_and_one_byte_more_is_refused() {
        let d = Dir::new("bound");
        assert_eq!(
            token(&d.file(&"x".repeat(4096), 0o600)).unwrap().len(),
            4096
        );
        assert!(token(&d.file(&"x".repeat(4097), 0o600))
            .unwrap_err()
            .ends_with("is over 4096 bytes: no token"));
    }

    #[test]
    fn a_token_its_user_alone_reads_is_read_and_trimmed() {
        let d = Dir::new("mine");
        for mode in [0o600, 0o400] {
            assert_eq!(token(&d.file("t0k3n\n", mode)).unwrap(), "t0k3n");
        }
    }

    #[test]
    fn a_token_others_can_read_or_write_is_refused_without_its_bytes() {
        let d = Dir::new("others");
        for mode in [0o640, 0o604, 0o620, 0o602, 0o644, 0o610, 0o601] {
            let e = token(&d.file("t0k3n", mode)).unwrap_err();
            assert!(e.contains("a token file is 0600"), "{mode:o}: {e}");
            assert!(!e.contains("t0k3n"), "{e}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_acl_entry_that_opens_the_file_is_refused() {
        let d = Dir::new("acl");
        let f = d.file("t0k3n", 0o600);
        assert_eq!(token(&f).unwrap(), "t0k3n", "no ACL");
        let chmod = |args: &[&str]| {
            let mut c = std::process::Command::new("/bin/chmod");
            c.args(args).arg(&f);
            assert!(crate::one_spawn::status(&mut c).unwrap().success());
        };
        chmod(&["+a", "everyone allow read"]);
        let e = token(&f).unwrap_err();
        assert!(
            e.ends_with("has an ACL entry: a token file is 0600 with none"),
            "{e}"
        );
        assert!(!e.contains("t0k3n"), "{e}");
        chmod(&["-N"]);
        assert_eq!(token(&f).unwrap(), "t0k3n", "its ACL removed");
    }

    #[test]
    fn a_file_that_is_not_one_token_is_refused() {
        let d = Dir::new("shape");
        for body in ["", "\n"] {
            assert!(token(&d.file(body, 0o600))
                .unwrap_err()
                .ends_with("is empty"));
        }
        for body in ["two tokens", "a\nb", "a\tb", "a\u{7f}b"] {
            let e = token(&d.file(body, 0o600)).unwrap_err();
            assert!(e.ends_with("is not one token on one line"), "{body:?}: {e}");
        }
        assert!(token(&d.0).unwrap_err().ends_with("is not a file"));
        assert!(token(&d.0.join("none")).is_err());
    }

    #[test]
    fn a_fifo_is_refused_at_once() {
        // A FIFO no one writes: a blocking open would wait for a writer.
        let d = Dir::new("fifo");
        let fifo = d.0.join("fifo");
        let made =
            crate::one_spawn::status(std::process::Command::new("mkfifo").arg(&fifo)).unwrap();
        assert!(made.success());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(token(&fifo).err());
        });
        let e = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the FIFO held the read");
        assert!(e.unwrap().ends_with("is not a file"));
    }
}
