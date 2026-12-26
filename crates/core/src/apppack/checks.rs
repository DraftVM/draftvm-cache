//! The static checks of a product before it is installed or stored: a Simulator build, by the namespace's Xcode, with
//! an `arm64` slice and a minimum OS the device's runtime meets. `read` takes the facts from the `.app` once; `check`
//! judges them and reads nothing.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Component, Path};
use std::process::Command;
use std::str::FromStr;

/// macOS's own reader of every property-list format (binary, XML), as the device's installer reads them.
pub(crate) const PLUTIL: &str = "/usr/bin/plutil";

/// `plutil`'s words for an absent key, as against one of another type ("expected to be string but is array"), shared
/// with `cf.rs` (`extract_key`) so absent vs non-string classification has one home.
#[cfg(any(target_os = "macos", test))]
pub(crate) const ABSENT: &str = "No value at that key path";

/// `DTPlatformName` of a Simulator product.
pub(crate) const SIMULATOR: &str = "iphonesimulator";

/// How much of the executable is read for its slices: a fat header's 8 bytes and 32 a slice, so over 100 slices.
pub(crate) const HEAD: u64 = 4096;

/// `CPU_TYPE_ARM64` (`<mach/machine.h>`: `CPU_TYPE_ARM | CPU_ARCH_ABI64`).
const CPU_ARM64: u32 = 0x0100_000c;
/// `MH_MAGIC_64` as a little-endian file starts (`<mach-o/loader.h>`), read big-endian.
const THIN_64: u32 = 0xcffa_edfe;
/// `FAT_MAGIC` and `FAT_MAGIC_64` (`<mach-o/fat.h>`), big-endian on disk; a slice's entry is 20 and 32 bytes.
const FAT: u32 = 0xcafe_babe;
const FAT_64: u32 = 0xcafe_babf;

/// An OS version, `major.minor.patch`, missing parts zero: `MinimumOSVersion`'s value and a runtime's, which the daemon
/// passes an uploaded app's judgement (`apps::prepare`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Version(pub [u32; 3]);

impl fmt::Display for Version {
    /// `26.5`, or `26.5.1` with a patch: as an agent reads a runtime's version.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            [major, minor, 0] => write!(f, "{major}.{minor}"),
            [major, minor, patch] => write!(f, "{major}.{minor}.{patch}"),
        }
    }
}

impl FromStr for Version {
    type Err = String;

    /// One to three dot-separated numbers; anything else is no version, never a guess.
    fn from_str(s: &str) -> Result<Self, String> {
        let mut v = [0u32; 3];
        let mut parts = s.split('.');
        for slot in &mut v {
            match parts.next() {
                Some(p) => *slot = p.parse().map_err(|_| format!("{s:?} is no OS version"))?,
                None => break,
            }
        }
        match parts.next() {
            None => Ok(Version(v)),
            Some(_) => Err(format!("{s:?} is no OS version")),
        }
    }
}

/// What the checks need of a built `.app`, read once (`read`); a pack keeps it as its facts (`Built::facts`), so a
/// hit is checked with no process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Product {
    /// `CFBundleIdentifier`: what `simctl launch` takes.
    pub bundle_id: String,
    /// `DTPlatformName`.
    pub platform: String,
    /// `DTXcodeBuild`.
    pub xcode_build: String,
    /// `MinimumOSVersion`.
    pub min_os: Version,
    /// Whether `CFBundleExecutable` carries an `arm64` slice.
    pub arm64: bool,
}

/// Why a product is not used for a device. The first three are `app_invalid`'s reasons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Invalid {
    /// Not a Simulator build.
    DeviceBuild,
    NoArm64,
    MinOsAboveRuntime,
    /// Built by another Xcode than the namespace's: a pack that cannot be this namespace's product.
    OtherXcodeBuild,
}

impl Invalid {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Invalid::DeviceBuild => "device_build",
            Invalid::NoArm64 => "no_arm64",
            Invalid::MinOsAboveRuntime => "min_os_above_runtime",
            Invalid::OtherXcodeBuild => "other_xcode_build",
        }
    }
}

/// The first check `product` fails for a device on `runtime` in the namespace of `xcode_build`, in the order an agent
/// can act on them: the wrong kind of build first, the device last.
pub(crate) fn check(product: &Product, xcode_build: &str, runtime: Version) -> Result<(), Invalid> {
    if product.platform != SIMULATOR {
        return Err(Invalid::DeviceBuild);
    }
    if !product.arm64 {
        return Err(Invalid::NoArm64);
    }
    if product.xcode_build != xcode_build {
        return Err(Invalid::OtherXcodeBuild);
    }
    if product.min_os > runtime {
        return Err(Invalid::MinOsAboveRuntime);
    }
    Ok(())
}

/// Maps a CoreFoundation `Pref` lookup to `string_at`'s contract, using `ABSENT` only for missing keys.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn extract_key(
    info: &Path,
    key: &str,
    pref: Option<crate::cf::Pref>,
) -> io::Result<String> {
    match pref {
        Some(crate::cf::Pref::String(v)) => Ok(v),
        Some(crate::cf::Pref::Missing) => Err(bad(format!(
            "{} has no string {key}: {ABSENT}",
            info.display()
        ))),
        Some(crate::cf::Pref::NonString) => Err(bad(format!(
            "{} has no string {key}: value is not a string",
            info.display()
        ))),
        None => Err(bad(format!(
            "{} has no string {key}: unreadable string",
            info.display()
        ))),
    }
}

/// The facts of the `.app` at `app`, read through `plutil` (`PLUTIL`; a parameter so tests run a fake on Linux). On
/// macOS with the system `PLUTIL`, `Info.plist` is parsed once in-process through CoreFoundation. An error is a
/// product that cannot be judged (no `Info.plist`, a key missing or not a string, no executable): the caller does not
/// record or install it.
pub(crate) fn read(plutil: &Path, app: &Path) -> io::Result<Product> {
    const KEYS: [&str; 5] = [
        "CFBundleExecutable",
        "CFBundleIdentifier",
        "DTPlatformName",
        "DTXcodeBuild",
        "MinimumOSVersion",
    ];
    let info = app.join("Info.plist");
    if let Some(res) = crate::cf::read_plist_keys(plutil, &info, &KEYS) {
        let raw = res?;
        let non_empty = |idx: usize| non_empty_key(&info, KEYS[idx], raw[idx].clone());
        let arm64 = executable_arm64(app, &non_empty(0)?)?;
        return Ok(Product {
            bundle_id: non_empty(1)?,
            platform: non_empty(2)?,
            xcode_build: non_empty(3)?,
            min_os: non_empty(4)?.parse().map_err(bad)?,
            arm64,
        });
    }
    let need = |key: &str| non_empty_key(&info, key, string_at(plutil, &info, key)?);
    let arm64 = executable_arm64(app, &need(KEYS[0])?)?;
    Ok(Product {
        bundle_id: need(KEYS[1])?,
        platform: need(KEYS[2])?,
        xcode_build: need(KEYS[3])?,
        min_os: need(KEYS[4])?.parse().map_err(bad)?,
        arm64,
    })
}

fn non_empty_key(info: &Path, key: &str, value: String) -> io::Result<String> {
    if value.is_empty() {
        return Err(bad(format!(
            "{} has no string {key}: empty",
            info.display()
        )));
    }
    Ok(value)
}

fn executable_arm64(app: &Path, executable: &str) -> io::Result<bool> {
    // The name is the product's own word: one file inside the `.app`, never a path out of it.
    let mut parts = Path::new(executable).components();
    if !matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    ) {
        return Err(bad(format!(
            "CFBundleExecutable {executable:?} is not a file name"
        )));
    }
    let mut head = Vec::new();
    File::open(app.join(executable))?
        .take(HEAD)
        .read_to_end(&mut head)?;
    Ok(arm64_slice(&head))
}

/// The string at top-level `key` of property list `info`: on macOS with `PLUTIL`, read in-process via CoreFoundation;
/// otherwise `plutil -extract <key> raw -expect string`. A key that is absent or of another type returns
/// `InvalidData` (absent carrying `ABSENT`), while host I/O errors keep their OS `ErrorKind`.
pub(crate) fn string_at(plutil: &Path, info: &Path, key: &str) -> io::Result<String> {
    if let Some(res) = crate::cf::read_plist_key(plutil, info, key) {
        return res;
    }
    spawned_string_at(plutil, info, key)
}

fn spawned_string_at(plutil: &Path, info: &Path, key: &str) -> io::Result<String> {
    let mut cmd = Command::new(plutil);
    cmd.args(["-extract", key, "raw", "-expect", "string", "-o", "-"])
        .arg(info);
    let out = crate::one_spawn::output(&mut cmd)?;
    let value = String::from_utf8_lossy(&out.stdout);
    let value = value.strip_suffix('\n').unwrap_or(&value);
    // An empty string exits 0 with only the newline: a value, which each caller that needs one refuses.
    if out.status.success() {
        return Ok(value.to_string());
    }
    Err(bad(format!(
        "{} has no string {key}: {}",
        info.display(),
        String::from_utf8_lossy(&out.stderr).trim()
    )))
}

fn bad(why: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

/// Whether the Mach-O file starting with `head` has an `arm64` slice: a thin 64-bit file of that CPU, or a fat one
/// listing it. Every read is bounds-checked and the walk ends at the bytes held, whatever count the header claims;
/// anything else (a script, a 32-bit or big-endian file, a cut header) has none.
pub fn arm64_slice(head: &[u8]) -> bool {
    let word = |at: usize, big: bool| {
        let b: [u8; 4] = head.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if big {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        })
    };
    let entry = match word(0, true) {
        Some(THIN_64) => return word(4, false) == Some(CPU_ARM64),
        Some(FAT) => 20,
        Some(FAT_64) => 32,
        _ => return false,
    };
    let slices = word(4, true).unwrap_or(0) as usize;
    (0..slices)
        .map_while(|i| word(i.checked_mul(entry)?.checked_add(8)?, true))
        .any(|cpu| cpu == CPU_ARM64)
}

#[cfg(test)]
pub(crate) mod tests;
