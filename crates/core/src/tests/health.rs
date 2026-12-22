//! `prepare`'s health check against real sockets: a serving one, a stopped or missing one, one that holds and never
//! answers (launchd's while the service is gone), and one whose service answers a little after it binds.

use super::{scratch, start, uid};
use crate::client::{
    counts, fresh, healthy, healthy_within, listing_marker, waited_line, LISTING_WAIT,
};
use crate::service::bind;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

// Slow by design: it runs the health check's tries out on a socket that never answers.
#[tokio::test]
async fn the_health_check_passes_on_a_serving_socket_and_fails_after_its_tries_otherwise() {
    let root = scratch("health");
    let s = start(&root).await;
    assert!(healthy(&s.socket).await);
    let socket = s.socket.clone();
    s.stop().await;
    assert!(
        !fs::exists(&socket).unwrap() || !healthy(&socket).await,
        "a stopped service is down"
    );
    assert!(!healthy(&root.join("absent.sock")).await);
    assert!(counts(&root.join("absent.sock"), uid()).await.is_none());
    // A socket that accepts into its backlog and never answers, as launchd's does while the service is gone: down
    // after HEALTH_TRIES tries of HEALTH_TIMEOUT each.
    let held = root.join("held.sock");
    let listener = std::os::unix::net::UnixListener::bind(&held).unwrap();
    let t0 = Instant::now();
    assert_eq!(
        healthy_within(&held, LISTING_WAIT).await,
        (false, None),
        "three tries and no marker: down, and no wait past the tries to report"
    );
    let took = t0.elapsed();
    assert_eq!(tries(&listener), 3);
    assert!(
        took >= Duration::from_millis(2900) && took < Duration::from_millis(3600),
        "{took:?}"
    );
}

/// The tries a check made against a socket that never accepts: each is a connection of its own, left in the backlog.
fn tries(held: &std::os::unix::net::UnixListener) -> usize {
    held.set_nonblocking(true).unwrap();
    std::iter::from_fn(|| held.accept().ok()).count()
}

/// A service still opening its store when the build is prepared: its socket accepts, the answer comes 1.5 s later,
/// past one try, and the build goes cached instead of `off (service_down)`.
#[tokio::test]
async fn a_service_that_answers_a_little_after_its_socket_is_bound_is_healthy() {
    let root = scratch("starting");
    let socket = root.join("cas.sock");
    let listener = bind(&socket).unwrap();
    let (r, s) = (root.clone(), socket.clone());
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let store = crate::store::Store::open(&r.join("store/27B52")).unwrap().0;
        let service = crate::service::Service::new(store, &r, crate::service::Log::stderr());
        let _ = crate::service::serve(
            listener,
            service,
            std::future::pending(),
            crate::service::STATUS_EVERY,
        )
        .await;
        drop(s);
    });
    let t0 = Instant::now();
    assert!(healthy(&socket).await);
    assert!(
        t0.elapsed() >= Duration::from_millis(1400),
        "{:?}",
        t0.elapsed()
    );
}

/// A service still listing its store past the health check's tries, as a cold first start of a large store does: its
/// `<socket>.listing` marker says so, the check keeps trying, and the answer at 3.5 s is healthy instead of `off
/// (service_down)`.
// Slow by design: the answer comes at 3.5 s, past the tries, as it checks.
#[tokio::test]
async fn a_service_still_listing_past_the_tries_is_waited_for() {
    let root = scratch("listing");
    let socket = root.join("cas.sock");
    let listener = bind(&socket).unwrap();
    let listing = crate::service::Listing::begin(&listener);
    assert!(
        listing_marker(&socket).exists(),
        "the marker beside the socket"
    );
    let r = root.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(3500)).await;
        let store = crate::store::Store::open(&r.join("store/27B52")).unwrap().0;
        let service = crate::service::Service::new(store, &r, crate::service::Log::stderr());
        drop(listing); // the service answers from here
        let _ = crate::service::serve(
            listener,
            service,
            std::future::pending(),
            crate::service::STATUS_EVERY,
        )
        .await;
    });
    let (ok, waited) = healthy_within(&socket, LISTING_WAIT).await;
    assert!(ok);
    assert!(
        waited.is_some_and(|w| w >= Duration::from_millis(3400)),
        "the wait past the tries is said: {waited:?}"
    );
    assert!(
        !listing_marker(&socket).exists(),
        "the marker went when it served"
    );
}

/// A service that answers at once says no wait; the line a wait prints names it in seconds.
#[tokio::test]
async fn a_service_that_answers_at_once_says_no_wait() {
    let s = start(&scratch("no-wait")).await;
    assert_eq!(healthy_within(&s.socket, LISTING_WAIT).await, (true, None));
    s.stop().await;
    assert_eq!(
        waited_line(Duration::from_millis(3512)),
        "draftvm: waited 3.5 s for the cache service"
    );
}

/// The wait is bounded from the first try, not by the marker's age alone: a marker a crash-looping service rewrites
/// every 300 ms on a socket that never answers is down once the wait passes (here 4.5 s, so five tries of 1 s), not
/// when the loop stops.
// Slow by design: it runs the 4.5 s wait out, the bound it checks.
#[tokio::test]
async fn a_marker_kept_fresh_is_waited_on_no_longer_than_the_wait() {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    let root = scratch("listing-loop");
    let socket = root.join("held.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let (marker, stop) = (
        listing_marker(&socket),
        std::sync::Arc::new(AtomicBool::new(false)),
    );
    let s = stop.clone();
    let rewriter = std::thread::spawn(move || {
        let t0 = Instant::now();
        while !s.load(Relaxed) && t0.elapsed() < Duration::from_secs(30) {
            let _ = fs::write(&marker, b"1\n");
            std::thread::sleep(Duration::from_millis(300));
        }
    });
    let t0 = Instant::now();
    let (ok, _) = healthy_within(&socket, Duration::from_millis(4500)).await;
    let took = t0.elapsed();
    stop.store(true, Relaxed);
    rewriter.join().unwrap();
    assert!(!ok);
    assert_eq!(tries(&listener), 5);
    assert!(
        took < Duration::from_millis(6500),
        "{took:?} against a 4.5 s wait"
    );
}

/// Only the service's own marker holds the check: a link, or a file another user owns, is no reason to wait.
#[test]
fn a_link_or_a_marker_the_socket_owner_does_not_own_is_not_fresh() {
    use std::os::unix::fs::MetadataExt;
    let root = scratch("listing-owner");
    let (marker, link) = (root.join("m.listing"), root.join("l.listing"));
    fs::write(&marker, b"1\n").unwrap();
    std::os::unix::fs::symlink(&marker, &link).unwrap();
    let mine = fs::symlink_metadata(&marker).unwrap();
    let (wait, made) = (Duration::from_secs(10), mine.modified().unwrap());
    let now = made + Duration::from_secs(1);
    assert!(fresh(&mine, mine.uid(), wait, now));
    assert!(!fresh(&mine, mine.uid() + 1, wait, now), "another owner's");
    let link_meta = fs::symlink_metadata(&link).unwrap();
    assert!(!fresh(&link_meta, mine.uid(), wait, now), "a link");
    // Younger than the wait, never as old as it.
    assert!(fresh(
        &mine,
        mine.uid(),
        wait,
        made + wait - Duration::from_nanos(1)
    ));
    assert!(
        !fresh(&mine, mine.uid(), wait, made + wait),
        "exactly the wait's age"
    );
}

#[test]
fn the_marker_is_beside_the_socket() {
    assert_eq!(
        listing_marker(Path::new("/Users/dv/.draftvm/cas-27B52.sock")),
        Path::new("/Users/dv/.draftvm/cas-27B52.sock.listing")
    );
}

/// The marker is made new, never written through what is at its path: a link planted there (aimed at a file the
/// service could write) is unlinked and its target left as it was.
#[tokio::test]
async fn the_marker_is_made_new_and_never_through_a_link() {
    let root = scratch("listing-link");
    let socket = root.join("cas.sock");
    let listener = bind(&socket).unwrap();
    let target = root.join("someone-elses");
    fs::write(&target, b"keep").unwrap();
    std::os::unix::fs::symlink(&target, listing_marker(&socket)).unwrap();
    let listing = crate::service::Listing::begin(&listener);
    assert_eq!(
        fs::read(&target).unwrap(),
        b"keep",
        "the link's target was written"
    );
    let m = fs::symlink_metadata(listing_marker(&socket)).unwrap();
    assert!(m.file_type().is_file(), "{m:?}");
    drop(listing);
    assert!(!listing_marker(&socket).exists());
}

/// The wait is bounded: a marker that stays fresh on a socket that never answers is down once the wait passes, and a
/// marker older than the wait (a service that died listing) is no reason to wait past the tries.
// Slow by design: it runs the listing wait out, then a stale marker's tries, the bounds it checks.
#[tokio::test]
async fn a_listing_past_its_wait_or_a_stale_marker_is_down() {
    let root = scratch("listing-bound");
    let socket = root.join("held.sock");
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    std::fs::write(listing_marker(&socket), b"1\n").unwrap();
    let t0 = Instant::now();
    assert!(!healthy_within(&socket, Duration::from_millis(4500)).await.0);
    let took = t0.elapsed();
    assert!(
        took >= Duration::from_millis(4400) && took < Duration::from_millis(6600),
        "{took:?}"
    );
    let old = std::time::SystemTime::now() - Duration::from_secs(60);
    fs::File::options()
        .write(true)
        .open(listing_marker(&socket))
        .unwrap()
        .set_modified(old)
        .unwrap();
    let t0 = Instant::now();
    assert!(!healthy(&socket).await);
    let took = t0.elapsed();
    assert!(
        took >= Duration::from_millis(2900) && took < Duration::from_millis(3600),
        "a stale marker: {took:?}"
    );
}
