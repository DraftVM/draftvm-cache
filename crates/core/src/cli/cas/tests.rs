//! The `cas` verb's flags, its start line and the service it serves on a socket; the store's budget is `tests_budget.rs`'.

use super::*;

fn parse(a: &[String]) -> Result<Args, String> {
    super::parse(crate::cli::PROGRAM.name, a)
}

async fn run(a: Args) -> Result<(), Box<dyn Error>> {
    super::run(a, None).await
}

fn argv(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// The start line with each count its own.
#[test]
fn the_start_line_says_what_the_store_holds_what_its_open_repaired_and_the_budget() {
    let a = parse(&argv(&[
        "--root",
        "/r",
        "--xcode-build",
        "27B52",
        "--socket",
        "/s.sock",
    ]))
    .unwrap();
    let index = Index {
        blobs: [([1; 32], 10), ([2; 32], 20)].into(),
        keys: [vec![1], vec![2], vec![3]].into(),
    };
    let dropped = crate::store::Dropped {
        path: "/x".into(),
        reason: "bad",
    };
    let rebuilt = Rebuilt {
        swept_tmp: 4,
        dropped: vec![dropped; 5],
    };
    assert_eq!(
        start_line(&a, &index, &rebuilt, 7, 4096, None),
        format!(
            "start: pid {}, store/27B52 holds 2 blobs of 30 bytes and 3 keys; swept 4 temp files, dropped 5 blobs \
             and values that failed their checks; the reaper keeps blobs under 7 bytes; serving Socket(\"/s.sock\"); \
             4096 open files; hashing the blobs in the background",
            std::process::id()
        )
    );
}

#[test]
fn gradle_listens_on_a_loopback_address_with_its_secret() {
    let base = [
        "--root",
        "/r",
        "--xcode-build",
        "gradle",
        "--socket",
        "/s.sock",
    ];
    let with = |extra: &[&str]| parse(&argv(&[&base[..], extra].concat()));
    assert_eq!(with(&[]).unwrap().gradle, None);
    for addr in ["127.0.0.1:5071", "[::1]:5071", "127.0.0.1:0"] {
        let a = with(&["--gradle-listen", addr, "--gradle-secret", "/k"]).unwrap();
        assert_eq!(
            a.gradle,
            Some((addr.parse().unwrap(), "/k".into())),
            "{addr}"
        );
    }
    for addr in [
        "0.0.0.0:5071",
        "10.0.0.2:5071",
        "[::]:5071",
        "localhost:5071",
        "5071",
    ] {
        let e = with(&["--gradle-listen", addr, "--gradle-secret", "/k"]).unwrap_err();
        assert!(
            e.starts_with("--gradle-listen takes a loopback ip:port"),
            "{addr}: {e}"
        );
    }
    for one in [
        ["--gradle-listen", "127.0.0.1:5071"],
        ["--gradle-secret", "/k"],
    ] {
        let e = with(&one).unwrap_err();
        assert!(
            e.starts_with("--gradle-listen and --gradle-secret go together"),
            "{e}"
        );
    }
    let xcode = parse(&argv(&[
        "--root",
        "/r",
        "--xcode-build",
        "27B52",
        "--socket",
        "/s.sock",
        "--gradle-listen",
        "127.0.0.1:5071",
        "--gradle-secret",
        "/k",
    ]))
    .unwrap_err();
    assert!(
        xcode.starts_with("--gradle-listen serves a store of its own, --xcode-build gradle"),
        "{xcode}"
    );
    let a = with(&[]).unwrap();
    for (files, open) in [(4096, 1024), (256, 108)] {
        let at = "127.0.0.1:5071".parse().unwrap();
        let line = start_line(
            &a,
            &Index::default(),
            &Rebuilt::default(),
            7,
            files,
            Some((at, open)),
        );
        let want = format!("serving Socket(\"/s.sock\") and Gradle's HTTP build cache on http://127.0.0.1:5071/cache/<app>/<env digest>/ ({open} connections); {files} open files; hashing");
        assert!(line.contains(&want), "{line}");
    }
}

#[test]
fn a_socket_or_a_launchd_name_and_the_rest() {
    let a = parse(&argv(&[
        "--root",
        "/r",
        "--xcode-build",
        "27B52",
        "--socket",
        "/s.sock",
    ]))
    .unwrap();
    assert_eq!(
        a,
        Args {
            root: "/r".into(),
            xcode_build: "27B52".into(),
            listen: Listen::Socket("/s.sock".into()),
            log: None,
            store_bytes: None,
            gradle: None,
        }
    );
    let a = parse(&argv(&[
        "--launchd-socket",
        "cas",
        "--root",
        "/r",
        "--xcode-build",
        "27B52",
        "--log",
        "/l",
    ]));
    if cfg!(target_os = "macos") {
        let a = a.unwrap();
        assert_eq!(
            (a.listen, a.log),
            (Listen::Launchd("cas".into()), Some("/l".into()))
        );
    } else {
        assert!(a
            .unwrap_err()
            .starts_with("--launchd-socket is macOS only\nusage:"));
    }
}

#[test]
fn exactly_one_listener_and_both_required_flags() {
    let base = ["--root", "/r", "--xcode-build", "27B52"];
    let with = |extra: &[&str]| parse(&argv(&[&base[..], extra].concat()));
    assert!(with(&[])
        .unwrap_err()
        .starts_with("exactly one of --socket and --launchd-socket"));
    assert!(with(&["--socket", "/s", "--launchd-socket", "cas"]).is_err());
    assert!(with(&["--socket"]).is_err(), "a flag without its value");
    let e = parse(&argv(&["--xcode-build", "27B52", "--socket", "/s"])).unwrap_err();
    assert!(
        e.starts_with("--root is missing\nusage: draftvm-cache cas"),
        "{e}"
    );
    assert!(parse(&argv(&["--root", "/r", "--socket", "/s"]))
        .unwrap_err()
        .starts_with("--xcode-build is missing"));
    assert!(parse(&argv(&[
        "--root",
        "/r",
        "--xcode-build",
        "..",
        "--socket",
        "/s"
    ]))
    .unwrap_err()
    .starts_with("Xcode build \"..\" refused: "));
}

#[test]
fn store_bytes_is_a_byte_count() {
    let base = argv(&["--root", "/r", "--xcode-build", "27B52", "--socket", "/s"]);
    let with = |n: &str| parse(&[base.clone(), argv(&["--store-bytes", n])].concat());
    assert_eq!(with("1048576").unwrap().store_bytes, Some(1 << 20));
    assert!(with("40%")
        .unwrap_err()
        .starts_with("--store-bytes takes a byte count, not 40%\nusage:"));
    assert_eq!(parse(&base).unwrap().store_bytes, None);
}

/// The usage line's word is the caller's name.
#[test]
fn the_usage_line_names_the_caller() {
    let e = super::parse("x", &[]).unwrap_err();
    assert!(
        e.starts_with(
            "exactly one of --socket and --launchd-socket\nusage: x cas --root <cache root> "
        ),
        "{e}"
    );
}

/// The volume's size against df's, an independent reading of the same statfs: within a percent.
#[test]
fn the_volume_size_is_what_df_says() {
    let dir = std::env::temp_dir();
    let out =
        crate::one_spawn::output(std::process::Command::new("df").arg("-k").arg(&dir)).unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let kb: u64 = text
        .lines()
        .nth(1)
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let ours = volume_bytes(&dir).unwrap();
    let theirs = kb * 1024;
    assert!(
        ours.abs_diff(theirs) <= theirs / 100,
        "statvfs {ours} against df {theirs}"
    );
    assert!(volume_bytes(std::path::Path::new("/no/such/dir")).is_err());
}

/// Gradle's secret is read by `cli::token`, the one reader of a secret: a file others may read stops the start before
/// the store opens.
#[tokio::test]
async fn a_gradle_secret_others_may_read_stops_the_start_before_the_store() {
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::temp_dir().join(format!("dvw-casg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let secret = root.join("secret");
    std::fs::write(&secret, "s3cret\n").unwrap();
    std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o644)).unwrap();
    // the bound only ends a hang: a secret the start took would serve until stopped
    let started = run(Args {
        root: root.clone(),
        xcode_build: "gradle".into(),
        listen: Listen::Socket(root.join("cas.sock")),
        log: None,
        store_bytes: None,
        gradle: Some(("127.0.0.1:0".parse().unwrap(), secret)),
    });
    let e = tokio::time::timeout(std::time::Duration::from_secs(60), started)
        .await
        .unwrap()
        .unwrap_err()
        .to_string();
    assert!(e.contains("a token file is 0600"), "{e}");
    assert!(!root.join("store").exists(), "the store was opened");
    let _ = std::fs::remove_dir_all(&root);
}

/// A second `cas` on the socket of a live one is refused, and must leave the live one's store alone: its temporary
/// file of a `Save` in flight.
#[tokio::test]
async fn a_second_service_on_a_live_socket_is_refused_before_it_touches_the_store() {
    let root = std::env::temp_dir().join(format!("dvw-cas-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let store_dir = root.join("store/27B52");
    let live = Store::open(&store_dir).unwrap().0;
    let socket = root.join("cas.sock");
    let listener = bind(&socket).unwrap();
    let served = tokio::spawn(serve(
        listener,
        Service::new(live, &root, Log::stderr()),
        std::future::pending(),
        STATUS_EVERY,
    ));
    let tmp = store_dir.join("tmp/1-0");
    std::fs::write(&tmp, b"half a blob").unwrap();
    let second = run(Args {
        root: root.clone(),
        xcode_build: "27B52".into(),
        listen: Listen::Socket(socket),
        log: None,
        store_bytes: None,
        gradle: None,
    })
    .await;
    assert!(second.unwrap_err().to_string().contains("already answers"));
    assert!(
        tmp.exists(),
        "the live service's Save in flight lost its temp file"
    );
    served.abort();
}
