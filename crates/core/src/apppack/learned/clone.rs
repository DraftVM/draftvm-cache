//! A file's APFS clone identity: the volume and the data stream it holds (`getattrlist`'s `ATTR_CMN_DEVID` and
//! `ATTR_CMNEXT_CLONEID`), read by path with no open, through links as the compiler reads the file. Pure clones share
//! a stream; a write to a stream two files hold gives the writer a stream of its own, but a store through a shared
//! mapping only once its pages are written back, seconds to tens of seconds later; a byte-identical copy has its own;
//! and a write in place to the only holder of a stream keeps its id, so an id alone proves no bytes: `content.rs`
//! takes one only anchored on the recording checkout's unchanged file. With `FSOPT_NOFOLLOW` the id would be a link's
//! own, and a React Native app's header links under `Pods/Headers/Public/` would read as other streams.

/// A file's volume and the id of the data stream it holds.
pub(in crate::apppack) type CloneId = (u32, u64);

// One body per platform, each in a module of its own name; callers use `clone_id`.
#[cfg(target_os = "macos")]
pub(in crate::apppack) use apfs::clone_id;
#[cfg(not(target_os = "macos"))]
pub(in crate::apppack) use no_clone::clone_id;

#[cfg(target_os = "macos")]
mod apfs {
    use super::CloneId;
    use std::path::Path;

    /// The clone identity of the file at `path`, or none: a volume that does not track clones (no
    /// `ATTR_CMNEXT_CLONEID` returned), a path that cannot be asked, or a negative volume number. Its volume half is
    /// untested here, on one volume: a stream id is the volume's own.
    pub(in crate::apppack) fn clone_id(path: &Path) -> Option<CloneId> {
        use std::os::unix::ffi::OsStrExt;
        #[repr(C, packed(4))]
        struct Answer {
            length: u32,
            returned: libc::attribute_set_t,
            dev: libc::dev_t,
            clone: u64,
        }
        let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        // SAFETY: an all-zero attrlist and answer are valid values of these plain C structs.
        let mut list: libc::attrlist = unsafe { std::mem::zeroed() };
        list.bitmapcount = libc::ATTR_BIT_MAP_COUNT;
        list.commonattr = libc::ATTR_CMN_RETURNED_ATTRS | libc::ATTR_CMN_DEVID;
        list.forkattr = libc::ATTR_CMNEXT_CLONEID;
        // SAFETY: as above.
        let mut answer: Answer = unsafe { std::mem::zeroed() };
        // SAFETY: getattrlist(2) reads the NUL-terminated path and the attrlist, and writes at most the given size into
        // the answer, which this call owns; it keeps no pointer past the call.
        let rc = unsafe {
            libc::getattrlist(
                path.as_ptr(),
                (&raw mut list).cast(),
                (&raw mut answer).cast(),
                std::mem::size_of::<Answer>(),
                libc::FSOPT_ATTR_CMN_EXTENDED,
            )
        };
        let returned = answer.returned;
        let asked = returned.commonattr & libc::ATTR_CMN_DEVID != 0
            && returned.forkattr & libc::ATTR_CMNEXT_CLONEID != 0;
        let clone = answer.clone;
        let dev = u32::try_from(answer.dev).ok()?;
        (rc == 0 && asked && clone != 0).then_some((dev, clone))
    }
}

#[cfg(not(target_os = "macos"))]
mod no_clone {
    use super::CloneId;
    use std::path::Path;

    /// No clone identity off macOS: every file is read.
    pub(in crate::apppack) fn clone_id(_path: &Path) -> Option<CloneId> {
        None
    }
}

#[cfg(test)]
mod tests;
