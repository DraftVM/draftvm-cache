//! The client side of the service's socket, for `prepare`'s health check, the runner's counts and the tests: tonic
//! over a Unix socket.

use crate::rpc::counts::counts_client::CountsClient;
use crate::rpc::counts::{CountsReply, CountsRequest, RecordRequest, StatsReply, StatsRequest};
use crate::rpc::kv::get_value_response::Outcome;
use crate::rpc::kv::key_value_db_client::KeyValueDbClient;
use crate::rpc::kv::GetValueRequest;
use crate::wire::PackStatus;
use hyper_util::rt::TokioIo;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::net::UnixStream;
use tonic::transport::{Channel, Endpoint, Uri};

/// One try of the health check: a socket that holds a build costs it about a second per cache operation, so a service
/// slower than this, `HEALTH_TRIES` times, is a down one.
const HEALTH_TIMEOUT: Duration = Duration::from_secs(1);

/// The health check's key: 65 bytes like the plugin's, `draftvm-health` then zeros; no build ever puts it.
pub(crate) const HEALTH_KEY: [u8; 65] = health_key();

const fn health_key() -> [u8; 65] {
    let tag = b"draftvm-health";
    let mut k = [0; 65];
    let mut i = 0;
    while i < tag.len() {
        k[i] = tag[i];
        i += 1;
    }
    k
}

/// A channel to the service at `socket`. The URI is a placeholder: the connector opens the socket.
pub(crate) async fn connect(socket: &Path) -> Result<Channel, tonic::transport::Error> {
    let path = socket.to_path_buf();
    Endpoint::from_static("http://cas.sock")
        .connect_with_connector(tower::service_fn(move |_: Uri| {
            let path = path.clone();
            async move { Ok::<_, std::io::Error>(TokioIo::new(UnixStream::connect(path).await?)) }
        }))
        .await
}

/// How many `HEALTH_TIMEOUT`s the health check waits on a socket that accepts but has not answered: a service still
/// opening its store binds first and answers once it has listed it, and launchd holds the socket through a restart;
/// past this a socket that holds is a service that is down, unless its listing marker says it is still listing
/// (`LISTING_WAIT`).
const HEALTH_TRIES: u32 = 3;

/// How long from its first try, counted in tries of `HEALTH_TIMEOUT`, the health check keeps trying past
/// `HEALTH_TRIES` while the service beside the socket says it is still listing its store (`listing_marker`): a cold
/// first start listed a 40 GB store's 150,000 files in 2.00 to 2.37 s, 0.6 s inside the 3 s of the tries at best, so
/// 10 s is four times that, for a larger store or a slower disk. A marker older than this is a service that died listing.
pub(crate) const LISTING_WAIT: Duration = Duration::from_secs(10);

/// The marker beside `socket` that says its service is still listing its store.
pub(crate) fn listing_marker(socket: &Path) -> PathBuf {
    let mut beside = socket.as_os_str().to_owned();
    beside.push(".listing");
    PathBuf::from(beside)
}

/// True when the service answered the health `GetValue` with `KEY_NOT_FOUND` or `SUCCESS`: within `HEALTH_TIMEOUT` of
/// a try, up to `HEALTH_TRIES` tries while the socket accepts, and on while its listing marker is younger than
/// `LISTING_WAIT`, for as many tries as fill that wait from the first; a socket that refuses or is missing is down at once.
/// A check that ran past its tries says how long it waited, on stderr, cached or not: a build's wait is never silent,
/// and a `--json` answer on stdout stays one line.
pub(crate) async fn healthy(socket: &Path) -> bool {
    let (ok, waited) = healthy_within(socket, LISTING_WAIT).await;
    if let Some(w) = waited {
        eprintln!("{}", waited_line(w));
    }
    ok
}

/// The line a check that ran past its tries prints.
pub(crate) fn waited_line(waited: Duration) -> String {
    format!(
        "draftvm: waited {:.1} s for the cache service",
        waited.as_secs_f64()
    )
}

/// `healthy` with the listing's wait given, for the tests: whether it answered, and how long the check took when it ran
/// past `HEALTH_TRIES`.
pub(crate) async fn healthy_within(
    socket: &Path,
    listing_wait: Duration,
) -> (bool, Option<Duration>) {
    let t0 = Instant::now();
    let waited = |tries| (tries > HEALTH_TRIES).then(|| t0.elapsed());
    // A try that holds lasts its whole `HEALTH_TIMEOUT`, so the wait from the first try is a count of tries, which also
    // bounds the loop whatever the marker says.
    let most = u32::try_from(listing_wait.as_nanos().div_ceil(HEALTH_TIMEOUT.as_nanos()))
        .unwrap_or(u32::MAX)
        .max(HEALTH_TRIES);
    for tries in 1..=most {
        if let Some(ok) = one_try(socket).await {
            return (ok, waited(tries));
        }
        if tries >= HEALTH_TRIES && !listing(socket, listing_wait) {
            return (false, waited(tries));
        }
    }
    (false, waited(most))
}

/// One try of the health check: the answer, false for a socket that refuses or an error, None for a socket that
/// accepted and has not answered within `HEALTH_TIMEOUT` (a service opening its store).
async fn one_try(socket: &Path) -> Option<bool> {
    let Ok(channel) = connect(socket).await else {
        return Some(false);
    };
    let mut c = KeyValueDbClient::new(channel);
    let check = c.get_value(GetValueRequest {
        key: HEALTH_KEY.to_vec(),
    });
    match tokio::time::timeout(HEALTH_TIMEOUT, check).await {
        Ok(Ok(r)) => Some(r.into_inner().outcome() != Outcome::Error),
        Ok(Err(_)) => Some(false),
        Err(_) => None,
    }
}

/// True while the service beside `socket` says it is listing its store (`fresh`), the marker read as it is, never
/// through a link.
fn listing(socket: &Path, wait: Duration) -> bool {
    let (Ok(m), Ok(s)) = (
        std::fs::symlink_metadata(listing_marker(socket)),
        std::fs::symlink_metadata(socket),
    ) else {
        return false;
    };
    fresh(
        &m,
        std::os::unix::fs::MetadataExt::uid(&s),
        wait,
        std::time::SystemTime::now(),
    )
}

/// A marker to wait on: a regular file, not a link, owned by `owner`, the socket's owner (the service, or launchd for
/// it), and younger than `wait`. A user who may add a name beside a socket could plant one, so a marker another owns,
/// or a link, must not stretch a build's wait. An mtime later than `now` says nothing.
pub(crate) fn fresh(
    m: &std::fs::Metadata,
    owner: u32,
    wait: Duration,
    now: std::time::SystemTime,
) -> bool {
    m.file_type().is_file()
        && std::os::unix::fs::MetadataExt::uid(m) == owner
        && m.modified()
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age < wait)
}

/// The service's counts for `uid`, or None when it does not answer within `HEALTH_TIMEOUT`.
pub(crate) async fn counts(socket: &Path, uid: u32) -> Option<CountsReply> {
    ask(
        socket,
        |mut c| async move { c.get(CountsRequest { uid }).await },
    )
    .await
}

/// The service's own state, or None when it does not answer within `HEALTH_TIMEOUT`.
pub async fn stats(socket: &Path) -> Option<StatsReply> {
    ask(
        socket,
        |mut c| async move { c.stats(StatsRequest {}).await },
    )
    .await
}

pub(crate) const RECORD_TIMEOUT: Duration = Duration::from_millis(100);

pub(crate) async fn record(socket: &Path, req: RecordRequest) -> bool {
    record_within(socket, req, record_wait()).await
}

/// `record` with its wait given. Only an answer is waited for: a socket nothing listens on is false at once, with
/// none of the wait spent.
pub(crate) async fn record_within(socket: &Path, req: RecordRequest, wait: Duration) -> bool {
    let call = async {
        let channel = connect(socket).await.ok()?;
        CountsClient::new(channel).record(req).await.ok()
    };
    matches!(tokio::time::timeout(wait, call).await, Ok(Some(_)))
}

/// `RECORD_TIMEOUT`. A debug build, the one `cargo test` runs, takes the wait in milliseconds from
/// `DRAFTVM_TEST_RECORD_MS` for the binaries' process tests, which count the records a verb sent: a count that must
/// land cannot rest on a wait a loaded Mac outlasts, as `build`'s `simctl_bin` takes its fake; a release build never
/// reads it. A value that is no number panics there: a test's mistake, never the product's wait back unseen.
fn record_wait() -> Duration {
    #[cfg(debug_assertions)]
    if let Ok(ms) = std::env::var("DRAFTVM_TEST_RECORD_MS") {
        let wait = ms
            .parse()
            .unwrap_or_else(|_| panic!("DRAFTVM_TEST_RECORD_MS={ms}: not a count of milliseconds"));
        return Duration::from_millis(wait);
    }
    RECORD_TIMEOUT
}

/// What a build tells the service (`record`): its cache's status when xcodebuild ran, the pack's status and reason.
pub(crate) fn built(o: &crate::build::pack::Outcome) -> RecordRequest {
    let pack = o.pack.to_link();
    RecordRequest {
        cache_status: o
            .build
            .as_ref()
            .map_or("", |b| b.cache.status.name())
            .into(),
        pack_status: pack_status_name(pack.status).into(),
        pack_reason: pack.reason,
    }
}

/// A pack status as `Counts.Record` and `PackResult` spell it.
pub(crate) fn pack_status_name(s: PackStatus) -> &'static str {
    match s {
        PackStatus::Hit => "hit",
        PackStatus::Miss => "miss",
        PackStatus::None => "none",
        PackStatus::Replayed => "replayed",
        PackStatus::Off => "off",
    }
}

/// One call to our `Counts` service, bounded by `HEALTH_TIMEOUT`; None for no answer or an error.
async fn ask<T, F>(socket: &Path, call: impl FnOnce(CountsClient<Channel>) -> F) -> Option<T>
where
    F: std::future::Future<Output = Result<tonic::Response<T>, tonic::Status>>,
{
    let read = async {
        Some(
            call(CountsClient::new(connect(socket).await.ok()?))
                .await
                .ok()?
                .into_inner(),
        )
    };
    tokio::time::timeout(HEALTH_TIMEOUT, read)
        .await
        .ok()
        .flatten()
}
