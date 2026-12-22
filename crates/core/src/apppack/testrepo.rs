//! A git checkout in a temporary folder for the app pack's tests, made by the real `git` with no user or system
//! config, so the manifest is read as the tool reads it; and the file helpers the app pack's and the build's tests
//! share (a file, its time, one put back).

use crate::apppack::{Destination, Target};
use crate::buildcache::Namespace;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

/// A lockfile that names react-native, and the `package.json` beside it: what makes a checkout recipe RN's.
pub const LOCK: &str =
    "{\n  \"packages\": {\n    \"node_modules/react-native\": {\"version\": \"0.87.1\"}\n  }\n}\n";
pub const PACKAGE_JSON: &str = "{\"dependencies\": {\"react-native\": \"0.87.1\"}}";

pub fn ns() -> Namespace {
    Namespace {
        app: "app".into(),
        xcode_build: "27B52".into(),
        env_digest: "e".repeat(64),
    }
}

pub fn target() -> Target {
    Target {
        scheme: "App".into(),
        configuration: "Debug".into(),
        archs: "arm64".into(),
        destination: Destination::Simulator {
            device_type: "iPhone-17".into(),
            runtime: "iOS-27-2".into(),
        },
    }
}

pub struct Repo {
    pub dir: PathBuf,
}

impl Repo {
    pub fn new(name: &str) -> Repo {
        Repo::at(crate::tests::temp(name))
    }

    pub fn at(dir: PathBuf) -> Repo {
        fs::create_dir_all(&dir).expect("the checkout's folder");
        let repo = Repo { dir };
        repo.git(&["init", "-q", "-b", "main"]);
        repo
    }

    pub fn git(&self, args: &[&str]) -> String {
        let out = crate::one_spawn::output(
            Command::new(crate::apppack::manifest::program())
                .arg("-C")
                .arg(&self.dir)
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@example.com",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .env_remove("GIT_INDEX_FILE"),
        )
        .expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    pub fn write(&self, path: &str, body: &str) {
        let full = self.dir.join(path);
        fs::create_dir_all(full.parent().expect("a parent")).expect("the file's folder");
        fs::write(full, body).expect("the file");
    }

    pub fn chmod(&self, path: &str, mode: u32) {
        fs::set_permissions(self.dir.join(path), fs::Permissions::from_mode(mode)).expect("chmod");
    }

    pub fn symlink(&self, to: &str, path: &str) {
        std::os::unix::fs::symlink(to, self.dir.join(path)).expect("the link");
    }

    /// `lib` added as a submodule at `path`, not yet committed.
    pub fn submodule(&self, lib: &Repo, path: &str) {
        let url = lib.dir.to_str().expect("utf-8");
        let allow = ["-c", "protocol.file.allow=always"];
        self.git(&[&allow[..], &["submodule", "add", "-q", url, path]].concat());
    }

    /// Everything on disk committed, deletions included.
    pub fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", "c"]);
    }
}

/// A build's start read from the file system's clock, later than every file written before the call. Linux stamps
/// a file from a clock up to a tick behind `SystemTime::now()`, so a write just after a start read from the
/// system's clock can be stamped before it; real builds run on APFS, which stamps from the
/// clock `now()` reads.
pub fn build_start() -> SystemTime {
    static PROBES: AtomicUsize = AtomicUsize::new(0);
    let probe = crate::tests::temp(&format!("clock-{}", PROBES.fetch_add(1, Ordering::Relaxed)));
    fs::create_dir_all(probe.parent().expect("a parent")).expect("the probe's folder");
    let mut stamps = std::iter::repeat_with(|| {
        fs::write(&probe, "").expect("the probe");
        let meta = fs::metadata(&probe).expect("the probe's metadata");
        meta.modified().expect("its time")
    });
    let first = stamps.next().expect("a stamp");
    let moved = stamps.find(|at| *at > first).expect("a later stamp");
    let _ = fs::remove_file(&probe);
    moved
}

/// `path`'s modification time set to `at`. Opened to read: a blob is mode 0444, and a folder opens no other way.
pub fn set_modified(path: &Path, at: SystemTime) {
    let file = fs::File::open(path).expect("the file");
    file.set_modified(at).expect("its time");
}

/// How far back a test sets an older time.
pub const HOUR: Duration = Duration::from_secs(3600);

pub fn modified(path: &Path) -> SystemTime {
    fs::metadata(path)
        .expect("the file")
        .modified()
        .expect("its time")
}

/// A file at `path` holding `text`, its folders made.
pub fn file(path: &Path, text: &str) -> PathBuf {
    fs::create_dir_all(path.parent().expect("a parent")).expect("its folders");
    fs::write(path, text).expect("the file");
    path.to_path_buf()
}

/// The file at `path` put back holding `text`, its modification time `at`, as a restore or a `cp -p` of another
/// version leaves it: its change time is now, and cannot be set.
pub fn put_back(path: &Path, text: &str, at: SystemTime) {
    fs::write(path, text).expect("the file");
    set_modified(path, at);
}

pub fn name(path: &Path) -> String {
    let name = path.file_name().expect("a name");
    name.to_string_lossy().into_owned()
}

/// The names of what a folder of a store holds, sorted.
pub fn names(dir: &Path) -> Vec<String> {
    let entries = crate::store::entries(dir).expect("the folder");
    let mut names: Vec<String> = entries.iter().map(|p| name(p)).collect();
    names.sort();
    names
}

/// A kept tree's llbuild database at `derived`, holding `keys` as llbuild writes them (`N/abs/path` for a file node),
/// made by the same `/usr/bin/sqlite3` the tool reads it with.
pub fn build_db(derived: &Path, keys: &[String]) {
    let dir = derived.join("Build/Intermediates.noindex/XCBuildData");
    fs::create_dir_all(&dir).expect("the database's folder");
    let db = dir.join("build.db");
    let _ = fs::remove_file(&db);
    let mut sql =
        "begin; create table key_names (id integer primary key, key string unique);".to_string();
    for key in keys {
        sql += &format!(
            "insert into key_names (key) values (cast(x'{}' as text));\n",
            crate::store::hex(key.as_bytes())
        );
    }
    sql += "commit;";
    // On its input, not as an argument: a build's thousands of nodes pass an argument's length (128 KiB on Linux).
    let mut child = crate::one_spawn::spawn(
        Command::new("/usr/bin/sqlite3")
            .arg(&db)
            .stdin(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped()),
    )
    .expect("sqlite3 runs");
    std::io::Write::write_all(&mut child.stdin.take().expect("a pipe"), sql.as_bytes())
        .expect("the statements");
    let out = child.wait_with_output().expect("sqlite3 ends");
    assert!(
        out.status.success(),
        "sqlite3: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The record llbuild keeps of the file node `key` in the kept tree's database at `derived` (made by `build_db`):
/// `value` as its `rule_results.value`, the table made as llbuild makes it when it is not there.
pub fn record(derived: &Path, key: &str, value: &[u8]) {
    let hex = crate::store::hex;
    let sql = format!(
        "{RULE_RESULTS} insert into rule_results (key_id, value) select id, x'{}' from key_names \
         where key = cast(x'{}' as text);",
        hex(value),
        hex(key.as_bytes())
    );
    sqlite(derived, &sql);
}

/// llbuild's `rule_results` table, made when it is not there.
const RULE_RESULTS: &str = "create table if not exists rule_results (key_id INTEGER PRIMARY KEY, value BLOB, \
    signature INTEGER, built_at INTEGER, computed_at INTEGER, start REAL, end REAL, dependencies BLOB);";

/// `sql` run on the kept tree's database at `derived`.
fn sqlite(derived: &Path, sql: &str) {
    let db = derived.join("Build/Intermediates.noindex/XCBuildData/build.db");
    let out = crate::one_spawn::output(Command::new("/usr/bin/sqlite3").arg(&db).arg(sql))
        .expect("sqlite3 runs");
    assert!(
        out.status.success(),
        "sqlite3: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Every node of the kept tree's database at `derived` given the record `value`, in one statement, as `record` gives one.
pub fn record_all(derived: &Path, value: &[u8]) {
    let sql = format!(
        "{RULE_RESULTS} insert into rule_results (key_id, value) select id, x'{}' from key_names;",
        crate::store::hex(value)
    );
    sqlite(derived, &sql);
}

/// The value llbuild 26.6 and 27.2 record for an existing input whose stat is `meta` (`learned/file_info.rs`): the
/// kind 2, one `FileInfo`, device and inode 0, the mode, size and modification time, a checksum of zeros.
pub fn existing_input(meta: &fs::Metadata) -> Vec<u8> {
    use std::os::unix::fs::MetadataExt;
    let mut v = vec![2u8];
    v.extend(1u32.to_le_bytes());
    for field in [
        0,
        0,
        u64::from(meta.mode()),
        meta.len(),
        meta.mtime() as u64,
        meta.mtime_nsec() as u64,
    ] {
        v.extend(field.to_le_bytes());
    }
    v.extend([0u8; 32]);
    v
}

/// What a folder holds, entry by entry: a file's mode and bytes, a link's target, an empty folder.
pub fn tree(dir: &Path) -> std::collections::BTreeMap<String, String> {
    fn walk(root: &Path, rel: &str, out: &mut std::collections::BTreeMap<String, String>) {
        let mut empty = true;
        for entry in fs::read_dir(root.join(rel)).expect("a folder") {
            empty = false;
            let entry = entry.expect("an entry");
            let name = entry.file_name().into_string().expect("utf-8");
            let path = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            let meta = fs::symlink_metadata(entry.path()).expect("metadata");
            if meta.is_dir() {
                walk(root, &path, out);
            } else if meta.is_symlink() {
                let to = fs::read_link(entry.path()).expect("a link");
                out.insert(path, format!("link {}", to.display()));
            } else {
                let body =
                    String::from_utf8_lossy(&fs::read(entry.path()).expect("a file")).into_owned();
                out.insert(
                    path,
                    format!("file {:o} {body}", meta.permissions().mode() & 0o777),
                );
            }
        }
        if empty && !rel.is_empty() {
            out.insert(rel.to_string(), "dir".to_string());
        }
    }
    let mut out = std::collections::BTreeMap::new();
    walk(dir, "", &mut out);
    out
}
