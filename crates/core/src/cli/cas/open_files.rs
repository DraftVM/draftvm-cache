//! The process's open-file limit, raised at `cas` start: launchd starts an agent at a soft limit of 256 and systemd at
//! 1024, both far under their hard limits, and the Gradle front end's connection bound is worked out from the soft
//! limit in force (`gradle_connections`).

use std::io;

/// The soft limit asked for, within the hard one: `tracer.sh`'s number, at which every build test passes over ssh,
/// and room for `gradle_connections`' ceiling of 1024 beside the store's files. Never the hard limit itself: macOS's
/// is unlimited for an agent, and it refuses a soft limit past its own per-process maximum.
pub(super) const WANTED: u64 = 4096;

/// Raises the soft limit to `wanted` of the limits in force, and answers the soft limit the process runs at, read
/// again after the raise, with the error of a read or a raise that failed (0 when no read answered).
pub(super) fn raise() -> (u64, Option<io::Error>) {
    raise_with(read_limits, set_limits)
}

/// `raise` over its two calls, so its arms are tested without the process's own limit.
fn raise_with(
    read: impl Fn() -> io::Result<libc::rlimit>,
    set: impl FnOnce(u64, u64) -> io::Result<()>,
) -> (u64, Option<io::Error>) {
    let before = match read() {
        Ok(before) => before,
        Err(e) => return (0, Some(e)),
    };
    let want = wanted(before.rlim_cur, before.rlim_max);
    let refused = (want > before.rlim_cur)
        .then(|| set(want, before.rlim_max).err())
        .flatten();
    match read() {
        Ok(now) => (now.rlim_cur, refused),
        Err(e) => (before.rlim_cur, Some(refused.unwrap_or(e))),
    }
}

/// The start's lines on the open-file limit `files` the process runs at: the raise that failed (`unraised`), and with
/// Gradle's front end, a limit under `need`, the open files its floor of connections and the store's files beside
/// them take (`gradle::FILES_NEEDED`), which that floor then overbooks.
pub(super) fn lines(files: u64, unraised: Option<&io::Error>, need: Option<u64>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(e) = unraised {
        out.push(format!(
            "start: the open-file limit stays at {files}: its raise to {WANTED} failed: {e}"
        ));
    }
    if let Some(need) = need.filter(|need| files < *need) {
        out.push(format!(
            "start: the open-file limit {files} is under the {need} Gradle's floor of connections and the store's files \
             take, so a connection or a store file past it may fail to open: raise the job's limit"
        ));
    }
    out
}

/// The soft limit to run at: `WANTED` within the hard limit, and never below the soft one in force.
fn wanted(soft: u64, hard: u64) -> u64 {
    soft.max(WANTED.min(hard))
}

/// The open-file limits in force.
fn read_limits() -> io::Result<libc::rlimit> {
    let mut lim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit(2) writes one rlimit into `lim`, which is ours and live for the call.
    match unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) } {
        0 => Ok(lim),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Sets the open-file limits to `soft` within `hard`.
fn set_limits(soft: u64, hard: u64) -> io::Result<()> {
    let lim = libc::rlimit {
        rlim_cur: soft,
        rlim_max: hard,
    };
    // SAFETY: setrlimit(2) reads one rlimit, `lim`, which is ours and live for the call.
    match unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &lim) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNLIMITED: u64 = libc::RLIM_INFINITY;

    fn lim(soft: u64, hard: u64) -> libc::rlimit {
        libc::rlimit {
            rlim_cur: soft,
            rlim_max: hard,
        }
    }

    #[test]
    fn it_asks_for_4096_within_the_hard_limit_and_never_lowers_the_soft_one() {
        for (soft, hard, want) in [
            (256, UNLIMITED, 4096),
            (1024, 1_048_576, 4096),
            (256, 1000, 1000),
            (256, 256, 256),
            (8192, UNLIMITED, 8192),
            (4096, 4096, 4096),
        ] {
            assert_eq!(wanted(soft, hard), want, "soft {soft}, hard {hard}");
        }
    }

    /// Each arm, over a fake limit: a raise that lands is read back; one refused carries on at the limit it had, with
    /// the error; one that answers yet changes nothing reads as what it is; a limit already there is not set again; a
    /// read that fails answers 0, which the bound's floor takes.
    #[test]
    fn a_refused_raise_carries_on_at_the_limit_it_had() {
        let soft = std::cell::Cell::new(256);
        let landed = raise_with(
            || Ok(lim(soft.get(), UNLIMITED)),
            |s, h| {
                assert_eq!((s, h), (4096, UNLIMITED));
                soft.set(s);
                Ok(())
            },
        );
        assert_eq!((landed.0, landed.1.is_none()), (4096, true));
        let ignored = raise_with(|| Ok(lim(256, UNLIMITED)), |_, _| Ok(()));
        assert_eq!((ignored.0, ignored.1.is_none()), (256, true), "read back");
        let refused = raise_with(
            || Ok(lim(256, UNLIMITED)),
            |_, _| Err(io::Error::from_raw_os_error(libc::EINVAL)),
        );
        assert_eq!(
            (refused.0, refused.1.map(|e| e.raw_os_error())),
            (256, Some(Some(libc::EINVAL)))
        );
        let there = raise_with(|| Ok(lim(8192, UNLIMITED)), |_, _| panic!("set again"));
        assert_eq!((there.0, there.1.is_none()), (8192, true));
        let unread = raise_with(
            || Err(io::Error::from_raw_os_error(libc::EPERM)),
            |_, _| panic!("set without a read"),
        );
        assert_eq!((unread.0, unread.1.is_some()), (0, true));
    }

    /// The start's lines, from `raise` over the fake: a refused raise says the limit it stays at and why; a limit
    /// under what Gradle's floor of connections and the store's files take says so, with Gradle's front end alone.
    #[test]
    fn the_start_says_a_refused_raise_and_a_limit_gradles_floor_overbooks() {
        let (files, refused) = raise_with(
            || Ok(lim(256, UNLIMITED)),
            |_, _| Err(io::Error::from_raw_os_error(libc::EINVAL)),
        );
        let said = lines(files, refused.as_ref(), None);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(
            said[0]
                .starts_with("start: the open-file limit stays at 256: its raise to 4096 failed: "),
            "{said:?}"
        );
        assert!(lines(4096, None, None).is_empty());
        let need = crate::service::GRADLE_FILES_NEEDED;
        assert_eq!(need, 244);
        let under = lines(243, None, Some(need));
        assert_eq!(under.len(), 1, "{under:?}");
        assert!(
            under[0].starts_with("start: the open-file limit 243 is under the 244 "),
            "{under:?}"
        );
        assert!(lines(244, None, Some(need)).is_empty(), "at the need");
        assert!(lines(200, None, None).is_empty(), "no Gradle front end");
    }

    /// The call itself, without changing this process's limit: a read answers a soft limit within the hard one, and a
    /// set of a soft limit past its hard one is refused with the OS's error before anything changes (both kernels check
    /// it first), the limits left as they were.
    #[test]
    fn the_calls_read_the_limits_and_a_refused_set_changes_nothing() {
        let before = read_limits().unwrap();
        assert!(before.rlim_cur > 0 && before.rlim_cur <= before.rlim_max);
        let err = set_limits(before.rlim_cur, before.rlim_cur - 1).unwrap_err();
        assert_eq!(err.raw_os_error(), Some(libc::EINVAL));
        let after = read_limits().unwrap();
        assert_eq!(
            (after.rlim_cur, after.rlim_max),
            (before.rlim_cur, before.rlim_max)
        );
    }
}
