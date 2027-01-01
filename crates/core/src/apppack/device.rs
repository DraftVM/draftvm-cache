//! A product onto a device: install it unless the device holds it already, launch it, and see that it stays up. One
//! call, `Devices::start`, for a pack's hit and for the product of a build.
//!
//! What a device holds is remembered in `apps/devices/<udid>`: the product's hash, its bundle id, the container
//! `simctl get_app_container` named after our install and that folder's inode. The record is trusted only while the
//! device still names that container and the path still names that folder: an erased or recreated device names none
//! (`get_app_container` exits 2), and an install by anyone else names another, since every install, a plain reinstall
//! too, gets a new container folder with a new inode and the old path is gone; the inode is kept for an install at
//! the same path, which was not seen. The folder, not the executable's hash: a Debug product's executable is the same
//! stub for every build, its code in the debug dylib beside it. And what the folder holds (`contents`): every file's
//! size, modification time and inode, so a file of the installed app changed since the install (another tool, a hand
//! edit) is not relaunched as the pack. A record that is missing,
//! unreadable or stale costs one install.
//!
//! `apps/devices/<udid>.lock` (`flight::lock`) is held from the record's read to the end of the launch's watch, in
//! which an install's record is written, so two builds onto one device never read each other's install as their own;
//! a pack's bundle is made under it in `apps/devices/<udid>.staging`, only when the device needs an install, and
//! deleted after it. Each `simctl` call
//! under it holds it too (`Flight::pass_to`): a build killed while its install runs (the call is in a process group
//! of its own and lives on) leaves the device held until the install ends, so the next build never reads the
//! device while another's install is landing.

pub mod simctl;
mod stamp;

use crate::apppack::flight::{self, Flight};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use simctl::{Simctl, Udid};
use stamp::stamp;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

/// The most a device's record may hold: a few hundred bytes of JSON.
const RECORD_MAX: u64 = 64 << 10;

/// What the tool last installed on a device.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    /// The product's hash (`Pack::product`): equal for equal bytes under any key.
    product: String,
    bundle_id: String,
    /// The app's container on the device when the install ended.
    container: String,
    /// That folder's inode: another install at the same path is another folder.
    folder: u64,
    /// What the folder held when the install ended (`contents`).
    contents: String,
}

/// What each file of a bundle hashes to, SHA-256 hex by its path in the bundle.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Hashes(BTreeMap<String, String>);

impl Hashes {
    /// A product's files' hashes, from its entries.
    pub(in crate::apppack) fn of(entries: &[super::store::Entry]) -> Hashes {
        let files = entries.iter().filter_map(|e| match e {
            super::store::Entry::File { path, sha256, .. } => Some((path.clone(), sha256.clone())),
            _ => None,
        });
        Hashes(files.collect())
    }

    /// The SHA-256 hex blob names of the product's files, which this build's reaper spares until its record lands.
    pub(in crate::apppack) fn blobs(&self) -> impl Iterator<Item = &str> {
        self.0.values().map(String::as_str)
    }
}

/// The `.app` to install, asked for only when the device needs an install: given the device's staging folder, empty
/// and deleted after the install, it answers where the bundle is (a build's own product, or a pack's made there).
pub(crate) type Bundle<'a> = &'a dyn Fn(&Path) -> io::Result<PathBuf>;

/// A product running on a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Started {
    /// How long the install took; `None` when the device held the product and nothing was installed.
    pub(crate) installed: Option<Duration>,
    /// How long `simctl launch` took.
    pub(crate) launched: Duration,
    pub(crate) pid: libc::pid_t,
}

/// Why a product is not running on the device: each is the agent's to read, none an infrastructure error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failed {
    /// Another build held the device for a whole turn: `simctl`'s limits for an install and a launch, and
    /// its `slack`.
    Busy,
    /// `simctl install` failed: its stderr's end.
    Install(String),
    /// `simctl launch` failed: its stderr's end, and how long the install before it took (`None`: the device held
    /// the product and nothing was installed).
    Launch {
        why: String,
        installed: Option<Duration>,
    },
    /// The app was launched and its process was gone within the watch (`simctl::Limits::launch_watch`); the install
    /// before it as `Launch`'s.
    Crashed {
        pid: libc::pid_t,
        installed: Option<Duration>,
    },
}

/// The devices of one `simctl` set and the records of what they hold.
#[derive(Debug, Clone)]
pub(crate) struct Devices {
    pub(crate) simctl: Simctl,
    /// `apps/devices`, which the caller makes.
    pub(crate) dir: PathBuf,
}

impl Devices {
    /// Puts `bundle`'s `.app`, whose bytes hash to `product`, on `udid` and launches it. The install is skipped
    /// when the device holds this product; a product with no id (a build whose files could not land in the store)
    /// is always installed and leaves no record. An error is infrastructure: `simctl` cannot run, or the record's
    /// folder is gone.
    #[cfg(test)]
    pub(crate) fn start(
        &self,
        udid: &Udid,
        product: Option<&str>,
        bundle_id: &str,
        bundle: Bundle,
    ) -> io::Result<Result<Started, Failed>> {
        self.start_hashed(udid, product, None, bundle_id, bundle, &|| {})
    }

    /// `start`, with what each file of the bundle hashes to when the caller knows it (a pack's entries, what `land`
    /// read of a build's product), so the install's stamp (`stamp`) hashes nothing again, and `held` called once the
    /// device holds the app (installed now or before) and before its launch: a build's record reads and clean-up run
    /// from there (`keep.rs`), never beside the install.
    pub(crate) fn start_hashed(
        &self,
        udid: &Udid,
        product: Option<&str>,
        hashes: Option<&Hashes>,
        bundle_id: &str,
        bundle: Bundle,
        held: &dyn Fn(),
    ) -> io::Result<Result<Started, Failed>> {
        let wait = turn(self.simctl.limits);
        self.start_within(udid, (product, hashes), bundle_id, (bundle, held), wait)
    }

    fn start_within(
        &self,
        udid: &Udid,
        (product, hashes): (Option<&str>, Option<&Hashes>),
        bundle_id: &str,
        (bundle, held): (Bundle, &dyn Fn()),
        wait: Duration,
    ) -> io::Result<Result<Started, Failed>> {
        let lock = self.dir.join(format!("{}.lock", udid.as_str()));
        let Some(turn) = flight::lock(&lock, wait)? else {
            return Ok(Err(Failed::Busy));
        };
        let installed = match self.holds(udid, product, bundle_id, &turn)? {
            true => {
                // Marked used: a record unused for long is taken for a device that is gone (`leftovers::sweep`).
                let record = self.dir.join(udid.as_str());
                let opened = super::store::read::open(&record, RECORD_MAX);
                let _ = opened.and_then(|f| f.set_modified(std::time::SystemTime::now()));
                None
            }
            false => match self.install(udid, hashes, bundle, &turn)? {
                Ok(took) => Some(took),
                Err(why) => return Ok(Err(Failed::Install(why))),
            },
        };
        held();
        let launched = self.simctl.launch(udid, bundle_id, Some(&turn));
        // What the install leaves to do runs in the launch's watch, which waits anyway, and whatever the launch
        // answered: a refused or crashed launch still leaves the app installed.
        let watching = Instant::now();
        if installed.is_some() {
            self.recorded(udid, product, bundle_id, &turn)?;
        }
        let launch = match launched? {
            Ok(launch) => launch,
            Err(why) => return Ok(Err(Failed::Launch { why, installed })),
        };
        let watch = self.simctl.limits.launch_watch;
        if exited_within(launch.pid, watch.saturating_sub(watching.elapsed())) {
            return Ok(Err(Failed::Crashed {
                pid: launch.pid,
                installed,
            }));
        }
        Ok(Ok(Started {
            installed,
            launched: launch.took,
            pid: launch.pid,
        }))
    }

    /// Whether the record says `udid` holds `product` and the device still names the container of that install,
    /// the same folder.
    fn holds(
        &self,
        udid: &Udid,
        product: Option<&str>,
        bundle_id: &str,
        turn: &Flight,
    ) -> io::Result<bool> {
        let (Some(record), Some(product)) = (self.record(udid), product) else {
            return Ok(false);
        };
        if record.product != product || record.bundle_id != bundle_id {
            return Ok(false);
        }
        // The folder first: one that is gone, another folder or changed is no install of ours whatever the device
        // names, so `simctl` is asked only about a folder that still holds what was installed.
        if inode(&record.container) != Some(record.folder)
            || contents(Path::new(&record.container)).ok() != Some(record.contents)
        {
            return Ok(false);
        }
        let named = self.simctl.container(udid, bundle_id, Some(turn))?;
        Ok(named.as_deref() == Some(&record.container))
    }

    /// Installs the bundle made in the device's staging folder, which `recorded` clears after a passing install.
    fn install(
        &self,
        udid: &Udid,
        hashes: Option<&Hashes>,
        bundle: Bundle,
        turn: &Flight,
    ) -> io::Result<Result<Duration, String>> {
        let staging = self.staging(udid);
        // What a build killed mid-install left: under the device's lock, nobody else's.
        clear(&staging)?;
        fs::create_dir(&staging)?;
        let installed = match bundle(&staging).map(|app| (stamp(&app, hashes), app)) {
            Ok((Ok(()), app)) => self.simctl.install(udid, &app, Some(turn)),
            Ok((Err(e), _)) => Ok(Err(format!("the app's bundle could not be stamped: {e}"))),
            Err(e) => Ok(Err(format!("the app's bundle could not be made: {e}"))),
        };
        if !matches!(installed, Ok(Ok(_))) {
            clear(&staging)?;
        }
        installed
    }

    fn staging(&self, udid: &Udid) -> PathBuf {
        self.dir.join(format!("{}.staging", udid.as_str()))
    }

    /// After an install: the staging copy cleared, and what the device then holds recorded. An install whose
    /// container cannot be read, or of a product with no id, leaves no record: the next build installs again.
    fn recorded(
        &self,
        udid: &Udid,
        product: Option<&str>,
        bundle_id: &str,
        turn: &Flight,
    ) -> io::Result<()> {
        clear(&self.staging(udid))?;
        let path = self.dir.join(udid.as_str());
        let container = self.simctl.container(udid, bundle_id, Some(turn))?;
        let held = product.zip(container).and_then(|(product, container)| {
            Some(Record {
                product: product.to_string(),
                bundle_id: bundle_id.to_string(),
                folder: inode(&container)?,
                contents: contents(Path::new(&container)).ok()?,
                container,
            })
        });
        match held {
            Some(record) => {
                // Whole or not at all: written beside it and renamed over it, under the device's lock.
                let tmp = self.dir.join(format!("{}.tmp", udid.as_str()));
                fs::write(&tmp, serde_json::to_vec(&record)?)?;
                fs::rename(&tmp, &path)?;
            }
            // A record that will not go names the older install's container, which the device no longer names.
            None => drop(fs::remove_file(&path)),
        }
        Ok(())
    }

    /// The device's record; one that is missing or does not parse is no record.
    fn record(&self, udid: &Udid) -> Option<Record> {
        let path = self.dir.join(udid.as_str());
        serde_json::from_slice(&super::store::read::read(&path, RECORD_MAX).ok()?).ok()
    }
}

/// The inode of the folder at `path`, `None` when there is none.
fn inode(path: &str) -> Option<u64> {
    fs::metadata(path).ok().map(|m| m.ino())
}

/// What the installed app at `app` holds, as one SHA-256: each entry's path, and a file's size, modification time and
/// inode, a link's target, in path order. An edit of a file moves its modification time or, written to a new file and
/// renamed over it, its inode; an added or removed file moves the list. Not its bytes: hashing the bare React Native
/// app's 104 MB on every relaunch costs 224 ms where this costs 4.3 ms. Not the change time, which an extended
/// attribute or a mode moves without touching the app. So an edit that puts back the file's modification time and
/// keeps its inode is not seen; a hand or a tool that does that is no accident.
fn contents(app: &Path) -> io::Result<String> {
    let mut lines = Vec::new();
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(app.join(&folder))? {
            let rel = folder.join(entry?.file_name());
            let meta = fs::symlink_metadata(app.join(&rel))?;
            let line = if meta.is_dir() {
                folders.push(rel.clone());
                format!("{}\0d", rel.display())
            } else if meta.is_symlink() {
                let to = fs::read_link(app.join(&rel))?;
                format!("{}\0l\0{}", rel.display(), to.display())
            } else {
                let (secs, nanos) = (meta.mtime(), meta.mtime_nsec());
                format!(
                    "{}\0f\0{}\0{secs}.{nanos}\0{}",
                    rel.display(),
                    meta.len(),
                    meta.ino()
                )
            };
            lines.push(line);
        }
    }
    lines.sort();
    let mut h = Sha256::new();
    for line in lines {
        h.update(line.as_bytes());
        h.update(b"\n");
    }
    Ok(format!("{:x}", h.finalize()))
}

/// Deletes the folder at `path`; none there is done. Under the device's lock, so nothing makes one in between.
fn clear(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => fs::remove_dir_all(path),
        Err(_) => Ok(()),
    }
}

/// How long a build waits for another's turn on its device: an install and a launch at their limits, and the slack,
/// which holds the launch's watch and the record.
fn turn(limits: simctl::Limits) -> Duration {
    limits.install + limits.launch + limits.slack
}
const _: () =
    assert!(simctl::Limits::REAL.launch_watch.as_millis() < simctl::Limits::REAL.slack.as_millis());

/// Whether the process `pid` is gone before `watch` runs out. A process of another user answers `EPERM`: alive.
fn exited_within(pid: libc::pid_t, watch: Duration) -> bool {
    let until = Instant::now() + watch;
    loop {
        // SAFETY: kill(2) with signal 0 sends nothing and touches no memory; it only asks whether `pid` exists.
        let gone = unsafe { libc::kill(pid, 0) } != 0
            && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        if gone {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
pub(crate) mod tests;
