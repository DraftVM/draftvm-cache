//! macOS `CoreFoundation.framework` bindings backing `cf::read_plist_key`, `cf::read_plist_keys`, and
//! `cf::read_lane_defaults`.

use super::Pref;
use crate::apppack::checks::{extract_key, PLUTIL};
use crate::buildcache::args::defaults::{read_all, resolve_routes, Route};
use crate::buildcache::{StoredDefault, DEFAULTS_BIN, OVERRIDING_DEFAULT};
use std::error::Error;
use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::ptr;
use std::time::Duration;

/// Upper bound on an in-process plist read (4 MiB): Xcode `Info.plist` and `/Library/Preferences/*.plist` files are a
/// few KiB.
const MAX_PLIST_BYTES: u64 = 4_194_304;

type CFAllocatorRef = *const c_void;
type CFDataRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFErrorRef = *const c_void;
type CFPropertyListRef = *const c_void;
type CFStringRef = *const c_void;
type CFTypeRef = *const c_void;
type CFIndex = isize;
type CFTypeID = usize;
type CFStringEncoding = u32;

/// `<CoreFoundation/CFString.h>`: `kCFStringEncodingUTF8`.
const K_CF_STRING_ENCODING_UTF8: CFStringEncoding = 0x0800_0100;
/// `<CoreFoundation/CFPropertyList.h>`: `kCFPropertyListImmutable`.
const K_CF_PROPERTY_LIST_IMMUTABLE: usize = 0;

#[repr(C)]
#[derive(Clone, Copy)]
struct CFRange {
    location: CFIndex,
    length: CFIndex,
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFAllocatorDefault: CFAllocatorRef;
    static kCFPreferencesAnyApplication: CFStringRef;
    static kCFPreferencesCurrentUser: CFStringRef;
    static kCFPreferencesAnyHost: CFStringRef;
    static kCFPreferencesCurrentHost: CFStringRef;

    fn CFRelease(cf: CFTypeRef);
    fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;
    fn CFDictionaryGetTypeID() -> CFTypeID;
    fn CFStringGetTypeID() -> CFTypeID;
    fn CFDataCreate(allocator: CFAllocatorRef, bytes: *const u8, length: CFIndex) -> CFDataRef;
    fn CFPropertyListCreateWithData(
        allocator: CFAllocatorRef,
        data: CFDataRef,
        options: usize,
        format: *mut isize,
        error: *mut CFErrorRef,
    ) -> CFPropertyListRef;
    fn CFDictionaryGetValue(dict: CFDictionaryRef, key: CFTypeRef) -> CFTypeRef;
    fn CFStringCreateWithBytes(
        alloc: CFAllocatorRef,
        bytes: *const u8,
        num_bytes: CFIndex,
        encoding: CFStringEncoding,
        is_external_representation: u8,
    ) -> CFStringRef;
    fn CFStringGetLength(the_string: CFStringRef) -> CFIndex;
    fn CFStringGetBytes(
        the_string: CFStringRef,
        range: CFRange,
        encoding: CFStringEncoding,
        loss_byte: u8,
        is_external_representation: u8,
        buffer: *mut u8,
        max_buf_len: CFIndex,
        used_buf_len: *mut CFIndex,
    ) -> CFIndex;
    fn CFErrorCopyDescription(err: CFErrorRef) -> CFStringRef;
    fn CFPreferencesSynchronize(
        application_id: CFStringRef,
        user_name: CFStringRef,
        host_name: CFStringRef,
    ) -> u8;
    fn CFPreferencesCopyValue(
        key: CFStringRef,
        application_id: CFStringRef,
        user_name: CFStringRef,
        host_name: CFStringRef,
    ) -> CFPropertyListRef;
}

#[derive(Debug)]
pub(super) struct CfRef(CFTypeRef);

impl CfRef {
    /// # Safety
    /// `raw` must either be null or an owned CoreFoundation object returned by a Create/Copy call.
    pub(super) unsafe fn new(raw: CFTypeRef) -> Option<Self> {
        // Not `then_some(Self(raw))`, which builds the value and drops it on a null: CFRelease(NULL) traps.
        ptr::NonNull::new(raw.cast_mut()).map(|p| Self(p.as_ptr()))
    }

    fn as_ptr(&self) -> CFTypeRef {
        self.0
    }
}

impl Drop for CfRef {
    fn drop(&mut self) {
        // SAFETY: `CfRef::new`'s unsafe contract guarantees `self.0` is a non-null owned CF object.
        unsafe { CFRelease(self.0) };
    }
}

fn cf_string(s: &str) -> Option<CfRef> {
    let len = CFIndex::try_from(s.len()).ok()?;
    // SAFETY: `s.as_ptr()` is valid for `len` UTF-8 bytes; CFStringCreateWithBytes returns an owned ref or null.
    unsafe {
        CfRef::new(CFStringCreateWithBytes(
            kCFAllocatorDefault,
            s.as_ptr(),
            len,
            K_CF_STRING_ENCODING_UTF8,
            0,
        ))
    }
}

/// # Safety
/// `s` must be a valid, non-null `CFStringRef` alive for the duration of this call.
unsafe fn to_string(s: CFStringRef) -> Option<String> {
    // SAFETY: Caller guarantees `s` is a valid non-null CFStringRef.
    let len = unsafe { CFStringGetLength(s) };
    if len <= 0 {
        return Some(String::new());
    }
    let range = CFRange {
        location: 0,
        length: len,
    };
    let mut needed: CFIndex = 0;
    // SAFETY: Null buffer queries the exact UTF-8 byte count without writing.
    let converted = unsafe {
        CFStringGetBytes(
            s,
            range,
            K_CF_STRING_ENCODING_UTF8,
            0,
            0,
            ptr::null_mut(),
            0,
            &mut needed,
        )
    };
    if converted != len || needed < 0 {
        return None;
    }
    let size = usize::try_from(needed).ok()?;
    let mut buf = vec![0u8; size];
    let mut written: CFIndex = 0;
    // SAFETY: `buf` has `size == needed` writable bytes alive for the duration of the call.
    let converted = unsafe {
        CFStringGetBytes(
            s,
            range,
            K_CF_STRING_ENCODING_UTF8,
            0,
            0,
            buf.as_mut_ptr(),
            needed,
            &mut written,
        )
    };
    if converted != len || written != needed {
        return None;
    }
    String::from_utf8(buf).ok()
}

/// # Safety
/// `val` must be null or a valid `CFTypeRef` alive for the duration of this call.
unsafe fn classify(val: CFTypeRef) -> Option<Pref> {
    if val.is_null() {
        return Some(Pref::Missing);
    }
    // SAFETY: `val` is non-null and valid per caller contract.
    if unsafe { CFGetTypeID(val) != CFStringGetTypeID() } {
        return Some(Pref::NonString);
    }
    // SAFETY: Type ID check above guarantees `val` is a valid CFStringRef.
    unsafe { to_string(val) }.map(Pref::String)
}

fn read_regular_bounded(path: &Path) -> io::Result<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(invalid("not a regular file".into()));
    }
    let mut bytes = Vec::new();
    file.take(MAX_PLIST_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_PLIST_BYTES {
        return Err(invalid(format!("plist exceeds {MAX_PLIST_BYTES} bytes")));
    }
    Ok(bytes)
}

#[derive(Debug)]
pub(super) struct Plist(CfRef);

impl Plist {
    pub(super) fn from_file(path: &Path) -> io::Result<Self> {
        let bytes = read_regular_bounded(path)?;
        let len =
            CFIndex::try_from(bytes.len()).map_err(|_| invalid("plist is too large".into()))?;
        // SAFETY: `bytes.as_ptr()` is valid for `len` bytes; CFDataCreate copies and returns an owned ref or null.
        let data = unsafe { CfRef::new(CFDataCreate(kCFAllocatorDefault, bytes.as_ptr(), len)) }
            .ok_or_else(|| invalid("could not buffer plist".into()))?;
        let mut err: CFErrorRef = ptr::null();
        // SAFETY: `data` is a valid CFDataRef; `raw` and `err` (if non-null) are owned refs.
        let (plist, err_guard) = unsafe {
            let raw = CFPropertyListCreateWithData(
                kCFAllocatorDefault,
                data.as_ptr(),
                K_CF_PROPERTY_LIST_IMMUTABLE,
                ptr::null_mut(),
                &mut err,
            );
            (CfRef::new(raw), CfRef::new(err))
        };
        let Some(plist) = plist else {
            let detail = err_guard
                .as_ref()
                // SAFETY: `e` is a valid CFErrorRef; CFErrorCopyDescription returns an owned CFStringRef or null.
                .and_then(|e| unsafe { CfRef::new(CFErrorCopyDescription(e.as_ptr())) })
                // SAFETY: `d` is a valid non-null CFStringRef.
                .and_then(|d| unsafe { to_string(d.as_ptr()) })
                .unwrap_or_else(|| "invalid property list".into());
            return Err(invalid(detail));
        };
        Ok(Self(plist))
    }

    pub(super) fn is_dict(&self) -> bool {
        // SAFETY: `self.0` is a valid non-null CFPropertyListRef.
        unsafe { CFGetTypeID(self.0.as_ptr()) == CFDictionaryGetTypeID() }
    }

    pub(super) fn get(&self, key: &str) -> Option<Pref> {
        if !self.is_dict() {
            return Some(Pref::Missing);
        }
        let cf_key = cf_string(key)?;
        // SAFETY: `self.0` is verified as CFDictionaryRef; returned pointer is borrowed while `self.0` lives.
        let val = unsafe { CFDictionaryGetValue(self.0.as_ptr(), cf_key.as_ptr()) };
        // SAFETY: `val` is null or a valid CFTypeRef borrowed from `self.0`.
        unsafe { classify(val) }
    }
}

pub(super) fn preference(domain: Option<&str>, current_host: bool, key: &str) -> Option<Pref> {
    let cf_key = cf_string(key)?;
    let owned_domain = match domain {
        None => None,
        Some(d) => Some(cf_string(d)?),
    };
    // SAFETY: CoreFoundation global constants are immutable CFStringRefs; `owned_domain` lives across both calls.
    let val = unsafe {
        let app = owned_domain
            .as_ref()
            .map_or(kCFPreferencesAnyApplication, CfRef::as_ptr);
        let host = if current_host {
            kCFPreferencesCurrentHost
        } else {
            kCFPreferencesAnyHost
        };
        // Fail closed via `read_all` fallback if `cfprefsd` synchronization fails.
        if CFPreferencesSynchronize(app, kCFPreferencesCurrentUser, host) == 0 {
            return None;
        }
        CfRef::new(CFPreferencesCopyValue(
            cf_key.as_ptr(),
            app,
            kCFPreferencesCurrentUser,
            host,
        ))
    };
    let Some(val) = val else {
        return Some(Pref::Missing);
    };
    // SAFETY: `val` is a valid owned CFPropertyListRef alive for this call.
    unsafe { classify(val.as_ptr()) }
}

pub(crate) fn read_plist_key(plutil: &Path, info: &Path, key: &str) -> Option<io::Result<String>> {
    if plutil != Path::new(PLUTIL) {
        return None;
    }
    Some(read_plist_key_cf(info, key))
}

fn read_plist_key_cf(info: &Path, key: &str) -> io::Result<String> {
    let plist = Plist::from_file(info).map_err(|e| map_plist_err(info, Some(key), e))?;
    if !plist.is_dict() {
        return Err(invalid(format!(
            "{} has no string {key}: not a dictionary property list",
            info.display()
        )));
    }
    extract_key(info, key, plist.get(key))
}

pub(crate) fn read_plist_keys<const N: usize>(
    plutil: &Path,
    info: &Path,
    keys: &[&str; N],
) -> Option<io::Result<[String; N]>> {
    if plutil != Path::new(PLUTIL) {
        return None;
    }
    Some(read_plist_keys_cf(info, keys))
}

fn read_plist_keys_cf<const N: usize>(info: &Path, keys: &[&str; N]) -> io::Result<[String; N]> {
    let plist = Plist::from_file(info).map_err(|e| map_plist_err(info, None, e))?;
    if !plist.is_dict() {
        return Err(invalid(format!(
            "{} is not a dictionary property list",
            info.display()
        )));
    }
    let mut out = Vec::with_capacity(N);
    for key in keys {
        out.push(extract_key(info, key, plist.get(key))?);
    }
    out.try_into()
        .map_err(|_| invalid("unexpected plist key count".into()))
}

/// Preserve non-`InvalidData` host I/O errors (`EMFILE`, `EIO`, `PermissionDenied`) as their own kinds: this Mac's
/// failure, not the plist's.
fn map_plist_err(info: &Path, key: Option<&str>, e: io::Error) -> io::Error {
    if e.kind() != io::ErrorKind::InvalidData {
        return e;
    }
    match key {
        Some(k) => invalid(format!("{} has no string {k}: {e}", info.display())),
        None => invalid(format!("{}: {e}", info.display())),
    }
}

pub(crate) fn read_lane_defaults(
    program: &Path,
    routes: &[Route],
    wait: Duration,
) -> Option<Result<Option<StoredDefault>, Box<dyn Error>>> {
    if program != Path::new(DEFAULTS_BIN) {
        return None;
    }
    Some(resolve_routes(routes, wait, read_route_cf, |fb, rem| {
        read_all(program, Path::new(PLUTIL), fb, rem)
    }))
}

fn read_route_cf(route: &Route) -> Result<Option<Pref>, String> {
    if route.1.starts_with('/') {
        let plist_path = format!("{}.plist", route.1);
        match Plist::from_file(Path::new(&plist_path)) {
            Ok(plist) => Ok(plist.get(OVERRIDING_DEFAULT)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Some(Pref::Missing)),
            Err(e) => Err(format!(
                "{plist_path} cannot be checked as this user: {e}: xcodebuild may still read \
                 {OVERRIDING_DEFAULT} there, so each plist of a place it reads must open and parse as this user, \
                 or be removed"
            )),
        }
    } else {
        let domain = (route.1 != "-g").then_some(route.1.as_str());
        Ok(preference(
            domain,
            route.0 == "-currentHost",
            OVERRIDING_DEFAULT,
        ))
    }
}

fn invalid(why: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}
