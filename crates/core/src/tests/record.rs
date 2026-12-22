//! `Counts.Record`: what builds tell the service for its `Stats`, through its socket.

use super::{scratch, start};
use crate::client::{record, record_within};
use crate::rpc::counts::RecordRequest;
use std::collections::BTreeMap;
use std::time::Duration;

#[tokio::test]
async fn a_record_is_counted() {
    let root = scratch("record");
    let s = start(&root).await;
    let built = RecordRequest {
        cache_status: "partial".into(),
        pack_status: "miss".into(),
        pack_reason: "inputs_changed".into(),
    };
    assert!(record(&s.socket, built).await);
    let o = s.service.outcomes();
    assert_eq!(o.builds, BTreeMap::from([("partial", 1)]));
    assert_eq!(o.packs, BTreeMap::from([(("miss", "inputs_changed"), 1)]));
    s.stop().await;
}

/// A socket nothing listens on spends none of the record's wait, so a build never waits on a service
/// that is down: a missing file, and the socket's file a stopped service leaves behind. On tokio's paused clock,
/// which moves only by the timers the code waits on, a record given ten minutes ends with the clock where it was: a
/// sleep, a retry's backoff or the wait itself on that path fails here, on any host.
#[tokio::test(start_paused = true)]
async fn a_dead_socket_spends_none_of_the_records_wait() {
    let root = scratch("record-dead");
    let stale = root.join("stale.sock");
    drop(std::os::unix::net::UnixListener::bind(&stale).unwrap());
    // A child another test started can keep a copy of the listener past the drop, and a connect is taken meanwhile:
    // wait until the file refuses. A refusal is what the records below need, not a sign the listener is gone: a copy
    // still held refuses too once these connects fill its queue.
    let began = std::time::Instant::now();
    let refused = loop {
        match std::os::unix::net::UnixStream::connect(&stale) {
            Err(refused) => break refused,
            Ok(_) => assert!(
                began.elapsed() < Duration::from_secs(60),
                "the dropped listener still takes connects"
            ),
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(
        refused.kind(),
        std::io::ErrorKind::ConnectionRefused,
        "{refused}"
    );
    // The paused clock does not see a thread that blocks: the real one holds the two records, microseconds of work,
    // to 5 s together, three orders of magnitude past a loaded host and under any stall worth the name.
    let real = std::time::Instant::now();
    for path in [root.join("nobody.sock"), stale] {
        let t0 = tokio::time::Instant::now();
        assert!(!record_within(&path, RecordRequest::default(), Duration::from_secs(600)).await);
        assert_eq!(t0.elapsed(), Duration::ZERO, "{}", path.display());
    }
    assert!(
        real.elapsed() < Duration::from_secs(5),
        "{:?}",
        real.elapsed()
    );
}

#[test]
fn a_build_tells_its_pack() {
    use crate::build::pack::{Outcome, PackReport, Packed, Why};
    let off = Outcome {
        pack: PackReport::Built {
            why: Why::Off {
                reason: "no_device".into(),
                detail: "no --device was given".into(),
            },
            key: String::new(),
            packed: Packed::Unkeyed,
            device: None,
        },
        build: None,
        seconds: 0.0,
    };
    let want = RecordRequest {
        pack_status: "off".into(),
        pack_reason: "no_device".into(),
        ..Default::default()
    };
    assert_eq!(crate::client::built(&off), want);
}

/// A socket that takes the connection and never answers, as launchd's held socket does while the service restarts:
/// the record gives up at its wait, so the build goes on. On the paused clock the waits are exact: `record` ends at
/// the product's 100 ms and `record_within` at the wait it is given.
#[tokio::test(start_paused = true)]
async fn a_socket_that_never_answers_is_given_up_at_exactly_the_wait() {
    let path = scratch("record-hang").join("hang.sock");
    let held = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let _holder = std::thread::spawn(move || {
        let _conn = held.accept();
        std::thread::sleep(Duration::from_secs(30));
    });
    let t0 = tokio::time::Instant::now();
    assert!(!record(&path, RecordRequest::default()).await);
    let product = Duration::from_millis(100);
    assert_eq!(
        t0.elapsed(),
        product,
        "DRAFTVM_TEST_RECORD_MS set in this shell changes the wait"
    );
    let t0 = tokio::time::Instant::now();
    assert!(!record_within(&path, RecordRequest::default(), Duration::from_millis(500)).await);
    assert_eq!(t0.elapsed(), Duration::from_millis(500));
}
