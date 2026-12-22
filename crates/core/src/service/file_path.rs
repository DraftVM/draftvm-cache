//! The service reads with its own rights, so the path is a request from outside and is checked before a byte is read:
//! below `<root>/plugin` once resolved, and a regular file owned by the caller's uid. The service lands what `open`
//! checked by clone when it can (`Store::save_clone`), else by `read`.

use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

/// The most one `Save` makes the service hold: about 100 times the largest blob measured, 10.7 MB on the sample, and
/// a bound a peer's huge file cannot pass.
pub(super) const MAX_FILE_BLOB: u64 = 1 << 30;

/// The file at `path`, opened and checked, with its length; or why it was refused.
pub(super) fn open(
    path: &str,
    uid: Option<u32>,
    plugin_root: &Path,
) -> Result<(File, u64), String> {
    let uid = uid.ok_or("a file_path from a connection without a peer credential")?;
    let fail = |what: &str, e: std::io::Error| format!("file_path {path}: {what}: {e}");
    let root = fs::canonicalize(plugin_root).map_err(|e| fail("the plugin root", e))?;
    let real = fs::canonicalize(path).map_err(|e| fail("resolve", e))?;
    if !real.starts_with(&root) {
        return Err(format!("file_path {path} is outside {}", root.display()));
    }
    // O_NONBLOCK: a FIFO at the path would otherwise hold the open until a writer comes. A path swapped after the
    // resolve is caught by the owner check on what was opened.
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&real)
        .map_err(|e| fail("open", e))?;
    let m = f.metadata().map_err(|e| fail("stat", e))?;
    if !m.is_file() || m.uid() != uid {
        return Err(format!(
            "file_path {path} is not a regular file owned by uid {uid}"
        ));
    }
    if m.len() > MAX_FILE_BLOB {
        return Err(format!("file_path {path} is over {MAX_FILE_BLOB} bytes"));
    }
    Ok((f, m.len()))
}

/// The bytes of a file `open` checked, from its start. The plugin wrote the file before it sent the path and never
/// touches it again; `take` bounds one that grows.
pub(super) fn read(f: &File, len: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::with_capacity(len as usize);
    f.take(MAX_FILE_BLOB)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("file_path: read: {e}"))?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::scratch;
    use std::io::Write;

    /// The copy path a `Save` by `file_path` takes when no clone can be made: the file's bytes, whole.
    #[test]
    fn read_answers_the_whole_file() {
        let p = scratch("file-path-read").join("blob");
        let bytes: Vec<u8> = (0..70_000u32).map(|i| (i % 251) as u8).collect();
        File::create(&p).unwrap().write_all(&bytes).unwrap();
        assert_eq!(read(&File::open(&p).unwrap(), 70_000), Ok(bytes));
    }

    /// A file of exactly the cap is taken and one byte more is refused (sparse files: no gigabyte is written).
    #[test]
    fn open_takes_a_file_at_the_cap_and_refuses_one_over() {
        let root = scratch("file-path-cap");
        let p = root.join("blob");
        let uid = Some(crate::tests::uid());
        File::create(&p).unwrap().set_len(MAX_FILE_BLOB).unwrap();
        assert_eq!(
            open(p.to_str().unwrap(), uid, &root).unwrap().1,
            MAX_FILE_BLOB
        );
        File::create(&p)
            .unwrap()
            .set_len(MAX_FILE_BLOB + 1)
            .unwrap();
        let got = open(p.to_str().unwrap(), uid, &root).map(|(_, len)| len);
        assert!(got.unwrap_err().contains("is over"));
    }
}
