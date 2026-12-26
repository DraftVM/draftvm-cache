//! The build user's `OverridingXCConfigPath` default, which replaces every `-xcconfig` and so refuses the build, read
//! from every place xcodebuild reads it from.

use crate::buildcache::{this_uid, StoredDefault, OVERRIDING_DEFAULT, XCODEBUILD_DOMAIN};
use std::error::Error;
use std::ffi::CStr;
use std::io;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

/// Xcode's own domain, which xcodebuild reads the default from too.
const XCODE_DOMAIN: &str = "com.apple.dt.Xcode";

/// The Managed Preferences folder, MDM's: the machine's places, and each user's in a folder of its name.
const MANAGED: &str = "/Library/Managed Preferences";

/// A place `defaults` reads: its host flag (empty for none) and its domain, a path for a place only root writes.
pub(crate) type Route = (&'static str, String);

/// Where xcodebuild reads the default from for `user`, besides its arguments, most specific first: its own domain,
/// Xcode's and the global one, each plain and for the current host, all six replacing an agent's `-xcconfig` and
/// outranking a command-line setting; then the same three in each folder only root writes, `/Library/Preferences`,
/// the machine's Managed Preferences and the user's, read since a read needs no root, and whether xcodebuild reads
/// the default there unmeasured until a root run, so one set refuses the build, as a doubt does.
fn routes(user: &str) -> Vec<Route> {
    let mut all: Vec<Route> = [XCODEBUILD_DOMAIN, XCODE_DOMAIN, "-g"]
        .into_iter()
        .flat_map(|d| [("", d.to_string()), ("-currentHost", d.to_string())])
        .collect();
    let folders = [
        "/Library/Preferences".to_string(),
        MANAGED.to_string(),
        format!("{MANAGED}/{user}"),
    ];
    for folder in folders {
        for file in [XCODEBUILD_DOMAIN, XCODE_DOMAIN, ".GlobalPreferences"] {
            all.push(("", format!("{folder}/{file}")));
        }
    }
    all
}

/// The `defaults` the build reads the default through: the system's own by its path, never one found on `PATH`, where
/// a planted `defaults` would hide a set default.
pub(crate) const DEFAULTS_BIN: &str = "/usr/bin/defaults";

/// The `OverridingXCConfigPath` of the lane's user, `lane`, in the first of its routes that holds one: in-process
/// through CoreFoundation on macOS when `defaults == DEFAULTS_BIN` (bounded by `READ_WAIT`), or through a test's fake
/// `defaults` subprocess.
pub(crate) fn overriding_default(
    defaults: &Path,
    lane: u32,
) -> Result<Option<StoredDefault>, Box<dyn Error>> {
    lane_default(defaults, lane, READ_WAIT)
}

/// How long the reads may take, all of them at once: a stuck cfprefsd must never hold a build before its log exists,
/// and a read that does not answer in time is one that failed, which refuses the build. Ten at once took 0.54 to 1.45
/// s at a load average of 17 to 22, so 2 s would refuse a busy host's builds; the fifteen, the plist check and the
/// reads of only the places that exist are timed there too.
const READ_WAIT: Duration = Duration::from_secs(10);

/// The tool that tells whether a plist opens and parses as this user, `read_all`'s lint.
const PLUTIL: &str = "/usr/bin/plutil";

/// The lane's user's routes, read at once (`read_all`) as that user, the one whose domains xcodebuild reads: only
/// this process's own, the build's; a lane of another user is refused, since this user's domains are not the
/// lane's.
fn lane_default(
    program: &Path,
    lane: u32,
    wait: Duration,
) -> Result<Option<StoredDefault>, Box<dyn Error>> {
    let me = this_uid();
    if lane != me {
        return Err(format!(
            "the lane's {OVERRIDING_DEFAULT} default is read as the lane's user (uid {lane}), and this process runs \
             as another (uid {me}), whose domain is not the lane's: run the build as the lane's user"
        )
        .into());
    }
    let user = user_name(lane).ok_or_else(|| {
        format!("uid {lane} has no user name, so its Managed Preferences cannot be read: the build is refused")
    })?;
    let routes = routes(&user);
    if let Some(res) = crate::cf::read_lane_defaults(program, &routes, wait) {
        return res;
    }
    let found = read_all(program, Path::new(PLUTIL), &routes, wait)?;
    Ok(first_hit(&routes, found))
}

fn first_hit(routes: &[Route], found: Vec<Option<String>>) -> Option<StoredDefault> {
    routes.iter().zip(found).find_map(|(route, path)| {
        path.map(|path| StoredDefault {
            path,
            delete: delete(route),
        })
    })
}

#[cfg(any(target_os = "macos", test))]
mod resolve;
#[cfg(any(target_os = "macos", test))]
pub(crate) use resolve::resolve_routes;

/// The command that deletes the default from a route, as root for a place only root writes.
fn delete(route: &Route) -> String {
    let sudo = if route.1.starts_with("/Library/") {
        "sudo "
    } else {
        ""
    };
    format!("{sudo}defaults {}", shown(&words("delete", route)))
}

/// `defaults`' arguments for `verb` on a route: `[-currentHost] <verb> <domain> OverridingXCConfigPath`.
fn words<'a>(verb: &'a str, (host, domain): &'a Route) -> Vec<&'a str> {
    [host, verb, domain.as_str(), OVERRIDING_DEFAULT]
        .into_iter()
        .filter(|w| !w.is_empty())
        .collect()
}

/// Arguments as a shell line, one holding a space (`/Library/Managed Preferences/...`) quoted.
fn shown(words: &[&str]) -> String {
    let quoted: Vec<String> = words
        .iter()
        .map(|w| {
            if w.contains(' ') {
                format!("'{w}'")
            } else {
                w.to_string()
            }
        })
        .collect();
    quoted.join(" ")
}

/// A place named by its path is read only when its plist exists: `defaults read <path>` reads `<path>.plist` and
/// nothing else, so a missing one answers "does not exist" unread. Beside the reads, one `<lint> -lint` (`plutil`) of
/// the plists that exist (`plists`), since `defaults` answers "does not exist" for a plist it cannot open or parse as
/// for a missing one. A host without the program has no defaults system for xcodebuild to read (CI's Linux, against
/// the fake xcodebuild): no default anywhere. Any other failure, a plist that does not open and parse and no answer
/// in time included, is an error naming its read; the reads still running are stopped.
pub(crate) fn read_all(
    program: &Path,
    lint: &Path,
    routes: &[Route],
    wait: Duration,
) -> Result<Vec<Option<String>>, Box<dyn Error>> {
    let deadline = Instant::now() + wait;
    let plists = plists(routes)?;
    let asked = |(_, domain): &Route| {
        !domain.starts_with('/') || plists.contains(&format!("{domain}.plist"))
    };
    let mut reads = Reads(Vec::new());
    for route in routes {
        if !asked(route) {
            reads.0.push(None); // a place whose plist is missing: "does not exist", unread
            continue;
        }
        match spawn(program, &words("read", route)) {
            Ok(child) => reads.0.push(Some(child)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![None; routes.len()]),
            Err(e) => return Err(e.into()),
        }
    }
    let linter = lint.display().to_string();
    let lint_args: Vec<&str> = [linter.as_str(), "-lint"]
        .into_iter()
        .chain(plists.iter().map(String::as_str))
        .collect();
    let lint_failed = |why: &dyn std::fmt::Display| format!("{} failed: {why}", shown(&lint_args));
    if !plists.is_empty() {
        let child = spawn(lint, &lint_args[1..]).map_err(|e| lint_failed(&e))?;
        reads.0.push(Some(child));
    }
    let mut found = Vec::new();
    for (route, read) in routes.iter().zip(&mut reads.0) {
        let failed = |why: &dyn std::fmt::Display| {
            format!("defaults {} failed: {why}", shown(&words("read", route)))
        };
        let Some(child) = read.take() else {
            found.push(None); // not read: its plist is missing
            continue;
        };
        let out = answer(child, deadline, wait).map_err(|e| failed(&e))?;
        found.push(
            default_from(out.status.success(), &out.stdout, &out.stderr)
                .map_err(|why| failed(&why))?,
        );
    }
    if let Some(child) = reads.0.get_mut(routes.len()).and_then(Option::take) {
        let out = answer(child, deadline, wait).map_err(|e| lint_failed(&e))?;
        if !out.status.success() {
            let why = String::from_utf8_lossy(&out.stderr);
            let why = why.lines().collect::<Vec<_>>().join("; ");
            return Err(lint_failed(&format!(
                "{why}: xcodebuild may still read {OVERRIDING_DEFAULT} there, so each plist of a place it reads must \
                 open and parse as this user, or be removed"
            ))
            .into());
        }
    }
    Ok(found)
}

/// `program` with `args`, its answer piped and nothing on its input.
fn spawn(program: &Path, args: &[&str]) -> io::Result<Child> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::one_spawn::spawn(&mut cmd)
}

/// The plists of the routes named by a path that exist, which `read_all` reads and checks open and parse as this
/// user: `defaults` answers "does not exist" for a plist this user cannot open, one in a folder it cannot search and
/// one that is not a plist, as for a missing one, and xcodebuild may still read the first two through root's cfprefsd.
/// One whose existence this user cannot tell is an error.
fn plists(routes: &[Route]) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    for (_, domain) in routes.iter().filter(|(_, d)| d.starts_with('/')) {
        let plist = format!("{domain}.plist");
        match std::fs::metadata(&plist) {
            Ok(_) => found.push(plist),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(format!(
                    "{plist} cannot be checked as this user: {e}: xcodebuild may still read {OVERRIDING_DEFAULT} \
                     there, so its folder must be searchable by this user"
                ))
            }
        }
    }
    Ok(found)
}

/// The reads not yet answered, stopped and reaped when this drops, so none outlives a read that failed.
struct Reads(Vec<Option<Child>>);

impl Drop for Reads {
    fn drop(&mut self) {
        for child in self.0.iter_mut().flatten() {
            let _ = child.kill(); // one that has exited is reaped below all the same
            let _ = child.wait();
        }
    }
}

/// `child`'s output once it exits, or an error at `deadline`, or when its exit cannot be polled, when it is stopped and
/// reaped. Its answer is a line, which waits in the pipe until read here; one past the pipe's buffer would hold it
/// until the deadline and refuse the build.
fn answer(mut child: Child, deadline: Instant, wait: Duration) -> io::Result<Output> {
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return child.wait_with_output(),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill(); // a failed kill leaves a child that has exited; the read failed either way
                    child.wait()?;
                    let why = format!("no answer within {} ms", wait.as_millis());
                    return Err(io::Error::new(io::ErrorKind::TimedOut, why));
                }
                std::thread::sleep(POLL);
            }
            Err(e) => {
                let _ = child.kill(); // as above: the read failed, and the child must not outlive it
                let _ = child.wait();
                return Err(e);
            }
        }
    }
}

/// How often a read's exit is polled: a `defaults` read takes milliseconds.
const POLL: Duration = Duration::from_millis(5);

/// The login name of `uid`, which names its Managed Preferences folder; `None` when it has none.
fn user_name(uid: u32) -> Option<String> {
    let mut pwd = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut buf = vec![0 as libc::c_char; 4096];
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: getpwuid_r writes only into `pwd` and `buf`, both live for the call and of the sizes given, and sets
    // `found` to `pwd` or to null.
    let rc = unsafe {
        libc::getpwuid_r(
            uid,
            pwd.as_mut_ptr(),
            buf.as_mut_ptr(),
            buf.len(),
            &mut found,
        )
    };
    if rc != 0 || found.is_null() {
        return None;
    }
    // SAFETY: `found` is `pwd`, filled by the call, and its `pw_name` is a NUL-terminated string inside `buf`, alive here.
    let name = unsafe { CStr::from_ptr((*found).pw_name) };
    Some(name.to_string_lossy().into_owned())
}

/// `defaults read`'s answer: `None` only when it says the key or its domain does not exist (exit 1, in macOS 26's
/// words or macOS 27's), or prints a lone newline, an empty value, which xcodebuild reads as unset; anything else it
/// prints is the value, its one trailing newline taken off and nothing trimmed, since a value of whitespace alone
/// names a file xcodebuild reads; an error, `defaults`' own words, for any other failure, so a read that failed never
/// passes as unset.
fn default_from(success: bool, stdout: &[u8], stderr: &[u8]) -> Result<Option<String>, String> {
    let why = String::from_utf8_lossy(stderr);
    let absent = why.contains("does not exist")
        || why.contains("Could not find key")
        || (why.contains("Domain '") && why.contains("' not found"));
    match (success, stdout) {
        (true, b"\n") => Ok(None),
        (true, out) => {
            let value = out.strip_suffix(b"\n").unwrap_or(out);
            Ok(Some(String::from_utf8_lossy(value).into_owned()))
        }
        (false, _) if absent => Ok(None),
        (false, _) => Err(why.trim().to_string()),
    }
}

#[cfg(test)]
mod tests;
