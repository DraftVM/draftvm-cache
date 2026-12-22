//! The one way the app pack reads a file it did not just write (a blob, a record or its head, a device's record, a
//! learned input, a product's file): opened never through a link (`O_NOFOLLOW`; a learned input is the one exception,
//! `open_followed`, read through its links as the compiler read it) and never blocking on a FIFO or a device
//! (`O_NONBLOCK`, cleared once the open returned), its own `fstat` a regular file within a bound, and every byte read
//! through that one descriptor. A store file swapped for a link out of the store, a FIFO that would hang a lookup with
//! its key's flight held, a record of any size: each is an error, which the caller reads as a file that is not whole. `tests::no_other_read_of_a_store_path` greps the module for any other
//! open.

use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// The most a record may hold: 100,000 entries of a few hundred bytes, 2,048 learned inputs and 4 KiB of facts.
pub(in crate::apppack) const RECORD_MAX: u64 = 64 << 20;

/// The file at `path`, opened to read as the module's one protocol says; past `max` bytes, or no regular file, an
/// error of kind `InvalidData`.
pub(in crate::apppack) fn open(path: &Path, max: u64) -> io::Result<File> {
    open_with(path, max, libc::O_NOFOLLOW)
}

/// `open` through links: a file the build read (a learned input, installed or not), which the compiler read through
/// every link on its path (a pod's header behind CocoaPods' `Headers/` links), as `Stamp::read` stats it. Still never
/// blocking, and a regular file within `max`.
pub(in crate::apppack) fn open_followed(path: &Path, max: u64) -> io::Result<File> {
    open_with(path, max, 0)
}

fn open_with(path: &Path, max: u64, follow: libc::c_int) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(follow | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    let refuse = |what: String| io::Error::new(io::ErrorKind::InvalidData, what);
    if !meta.is_file() {
        return Err(refuse(format!("{} is no regular file", path.display())));
    }
    if meta.len() > max {
        return Err(refuse(format!("{} is over {max} bytes", path.display())));
    }
    // SAFETY: fcntl(2) on a descriptor this function owns, with plain integers; it touches no memory of ours.
    let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
    if flags == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: as above.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFL, flags & !libc::O_NONBLOCK) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(file)
}

/// The whole file at `path`, at most `max` bytes, read through the checked descriptor.
pub(crate) fn read(path: &Path, max: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open(path, max)?.take(max).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The SHA-256 and length of what `file` holds, read in pieces: a product's binary is hundreds of megabytes.
pub(in crate::apppack) fn hash(mut file: impl Read) -> io::Result<(String, u64)> {
    let (mut h, mut buf, mut total) = (Sha256::new(), vec![0u8; 1 << 16], 0u64);
    loop {
        match file.read(&mut buf)? {
            0 => return Ok((format!("{:x}", h.finalize()), total)),
            n => {
                h.update(&buf[..n]);
                total += n as u64;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::scratch;
    use std::fs;

    /// A link, a FIFO, a folder and a file over the bound are refused, at once; a regular file reads whole.
    #[test]
    fn only_a_regular_file_within_its_bound_is_read_and_nothing_blocks() {
        let top = scratch("store-read");
        fs::write(top.join("blob"), "bytes").unwrap();
        assert_eq!(read(&top.join("blob"), 5).unwrap(), b"bytes");
        assert_eq!(
            read(&top.join("blob"), 4).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        std::os::unix::fs::symlink(top.join("blob"), top.join("link")).unwrap();
        assert!(read(&top.join("link"), 5).is_err());
        let fifo = std::ffi::CString::new(top.join("fifo").to_str().unwrap()).unwrap();
        // SAFETY: mkfifo(2) reads the NUL-terminated path and touches no other memory.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        assert_eq!(
            read(&top.join("fifo"), 5).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        fs::create_dir(top.join("dir")).unwrap();
        assert!(read(&top.join("dir"), 5).is_err());
        let (id, len) = hash(open(&top.join("blob"), 5).unwrap()).unwrap();
        assert_eq!(
            (id.as_str(), len),
            (
                "277089d91c0bdf4f2e6862ba7e4a07605119431f5d13f726dd352b06f1b206a9",
                5
            )
        );
    }

    /// `O_NONBLOCK` is for the open alone: the file comes back blocking.
    #[test]
    fn an_opened_file_blocks_again() {
        let top = scratch("store-read-flags");
        fs::write(top.join("blob"), "bytes").unwrap();
        let file = open(&top.join("blob"), 5).unwrap();
        // SAFETY: fcntl(2) on a descriptor the test owns, with plain integers.
        let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
        assert_eq!(flags & libc::O_NONBLOCK, 0);
    }

    /// Every read of a path the app pack did not just write goes through `open`: no other open in these files.
    #[test]
    fn no_other_read_of_a_store_path() {
        let sources = [
            ("store.rs", include_str!("../store.rs")),
            ("store/product.rs", include_str!("product.rs")),
            ("store/reap.rs", include_str!("reap.rs")),
            ("store/record.rs", include_str!("record.rs")),
            ("decide.rs", include_str!("../decide.rs")),
            ("recording.rs", include_str!("../recording.rs")),
            ("learned.rs", include_str!("../learned.rs")),
            (
                "learned/installed.rs",
                include_str!("../learned/installed.rs"),
            ),
            ("learned/content.rs", include_str!("../learned/content.rs")),
            ("learned/seen.rs", include_str!("../learned/seen.rs")),
            ("device.rs", include_str!("../device.rs")),
            ("device/stamp.rs", include_str!("../device/stamp.rs")),
        ];
        for (name, text) in sources {
            // Up to the file's test module, not its first test-only item: a helper marked so mid-file (`Seen::none`)
            // would hide the code after it.
            let code = text
                .rsplit_once("#[cfg(test)]\nmod tests")
                .map_or(text, |(code, _)| code);
            for banned in [
                "File::open(",
                "fs::read(",
                "fs::read_to_string(",
                "read_if_present(",
                "open_at(",
            ] {
                assert!(!code.contains(banned), "{name} reads with {banned}");
            }
        }
    }
}
