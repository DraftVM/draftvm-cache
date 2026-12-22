//! What a caller runs beside the `cas` service: started once the store is open, given the service's cache root and
//! Xcode build, while the service answers; with none, the service answers alone. A test binary of its own: each
//! service takes SIGTERM and SIGINT for this process and serves until it exits.

// The helpers unwrap as the test does: clippy's test allowance reaches a cfg(test) module, not a free helper.
#[cfg(test)]
mod beside {
    use draftvm_cache_core::cli::{run, Beside, Program};
    use draftvm_cache_core::service::Service;
    use std::convert::Infallible;
    use std::future::Future;
    use std::path::{Path, PathBuf};
    use std::pin::Pin;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// The root and Xcode build the hook was given, set by its work once the service polls it.
    static GIVEN: Mutex<Option<(PathBuf, String)>> = Mutex::new(None);

    fn beside(
        _: &Arc<Service>,
        root: &Path,
        xcode_build: &str,
    ) -> Pin<Box<dyn Future<Output = Infallible> + Send>> {
        let given = (root.to_path_buf(), xcode_build.to_string());
        Box::pin(async move {
            *GIVEN.lock().unwrap() = Some(given);
            std::future::pending().await
        })
    }

    /// What the hook's work set, waited for at most 10 s: it runs beside the service, polled once the service serves.
    fn given() -> Option<(PathBuf, String)> {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let g = GIVEN.lock().unwrap().take();
            if g.is_some() || Instant::now() > until {
                return g;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// `cas` on a thread of its own with `hook`, in `dir`; returns once the service answers `Stats`, waited for at most
    /// 60 s, a bound that only ends a hang.
    fn serve(dir: &Path, hook: Option<Beside>) {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).unwrap();
        let socket = dir.join("cas.sock");
        let argv: Vec<String> = [
            "cas",
            "--root",
            dir.to_str().unwrap(),
            "--xcode-build",
            "27B52",
            "--socket",
            socket.to_str().unwrap(),
            "--log",
            dir.join("cas.log").to_str().unwrap(),
            "--store-bytes",
            "1048576",
        ]
        .map(String::from)
        .to_vec();
        std::thread::spawn(move || {
            let p = Program {
                name: "t",
                envfile: None,
                beside: hook,
            };
            let _ended = run(&p, &argv);
        });
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let until = Instant::now() + Duration::from_secs(60);
        while rt
            .block_on(draftvm_cache_core::client::stats(&socket))
            .is_none()
        {
            assert!(
                Instant::now() < until,
                "the service never answered: {:?}",
                std::fs::read_to_string(dir.join("cas.log"))
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn the_callers_work_beside_the_service_starts_with_its_root_and_xcode_build_and_none_serves() {
        let top = std::env::temp_dir().join(format!("dvc-beside-{}", std::process::id()));
        serve(&top.join("with"), Some(beside));
        assert_eq!(given(), Some((top.join("with"), "27B52".to_string())));
        // `cas` logs its start line with the budget `--store-bytes` gave; `start_line`'s own test holds its words.
        let log = std::fs::read_to_string(top.join("with/cas.log")).unwrap();
        let start = format!("start: pid {}, store/27B52 holds ", std::process::id());
        assert!(
            log.contains(&start) && log.contains("; the reaper keeps blobs under 1048576 bytes; "),
            "{log}"
        );
        serve(&top.join("none"), None);
        assert_eq!(*GIVEN.lock().unwrap(), None);
        // The services serve on until this process exits; their folders go now.
        let _ = std::fs::remove_dir_all(&top);
    }
}
