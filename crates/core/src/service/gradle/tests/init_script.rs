//! A Gradle init script reaches this front end, held by two files in testdata: the script
//! for fixed inputs, whose URL path and user are run here against the real front end; and the namespaces
//! it takes or refuses.

use super::rig::{Rig, KEY, SECRET};
use super::*;
use base64::Engine;

/// The script `NativeBuildEnv::render_gradle_init_script` renders for `http://127.0.0.1:5071`, app `nia`, digest
/// `agp-9.3.2`, push on: android's test holds its render equal to it.
const SCRIPT: &str = include_str!("../../../../testdata/gradle/init-script.gradle.kts");
/// One namespace a line, taken or refused: `wire::target` here and the render in android hold to each.
const NAMESPACES: &str = include_str!("../../../../testdata/gradle/namespaces.txt");

/// The string literal the script gives after `before`.
fn quoted<'a>(script: &'a str, before: &str) -> &'a str {
    let at = script
        .find(before)
        .unwrap_or_else(|| panic!("no {before} in {script}"));
    let rest = script[at + before.len()..].strip_prefix('"').unwrap();
    &rest[..rest.find('"').unwrap()]
}

/// Gradle sends `credentials { username; password }` as HTTP Basic, preemptively: built here from the script's user
/// and the secret the variable it names would hold, never from `wire::credential`, so a user the gate does not take
/// fails, as does a path `wire::target` refuses.
#[tokio::test(flavor = "multi_thread")]
async fn the_android_hosts_init_script_reaches_the_front_end() {
    let r = Rig::new("init-script").await;
    let url: hyper::Uri = quoted(SCRIPT, "url = uri(").parse().unwrap();
    assert_eq!(url.scheme_str(), Some("http"));
    assert!(SCRIPT.contains("password = System.getenv("), "{SCRIPT}");
    let user = quoted(SCRIPT, "username = ");
    let pair = [user.as_bytes(), b":", SECRET].concat();
    let basic = format!(
        "Authorization: Basic {}",
        base64::engine::general_purpose::STANDARD.encode(pair)
    );
    let path = format!("{}{KEY}", url.path());
    for (method, body, want) in [("PUT", &b"artifact"[..], 201), ("GET", b"", 200)] {
        let mut c = r.conn().await;
        c.send(&rig::request(
            method,
            &path,
            body,
            std::slice::from_ref(&basic),
        ))
        .await;
        let reply = c.reply(false).await;
        assert_eq!(reply.status, want, "{method} {path}");
        if method == "GET" {
            assert_eq!(reply.body, b"artifact");
        }
    }
}

#[test]
fn every_namespace_row_is_taken_or_refused_as_it_says() {
    let rows: Vec<&str> = NAMESPACES.lines().filter(|l| !l.starts_with('#')).collect();
    assert!(rows.len() >= 20, "{} rows", rows.len());
    for row in rows {
        let [verdict, app, digest] = row.split('\t').collect::<Vec<_>>()[..] else {
            panic!("a row is three fields: {row:?}");
        };
        assert!(matches!(verdict, "taken" | "refused"), "{row:?}");
        let taken = wire::target(&format!("/cache/{app}/{digest}/{KEY}")).is_ok();
        assert_eq!(taken, verdict == "taken", "{row:?}");
    }
}
