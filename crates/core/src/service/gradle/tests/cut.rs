//! The one line an answer cut mid-write is (`gradle/deadline.rs`: `Answering`), and none for a client without the
//! secret.

use super::rig::{at, auth, request, until, Rig, KEY};
use super::*;
use std::io::Write;

/// The line `connection` writes for a cut answer, once there is one (10 s).
pub(super) async fn cut_line(r: &Rig) -> String {
    let log = r.root.join("cas.log");
    let has = || fs::read_to_string(&log).unwrap().contains("was cut after");
    until("no line for the cut answer", has).await;
    let text = fs::read_to_string(&log).unwrap();
    let line = text.lines().find(|l| l.contains("was cut after")).unwrap();
    let want = format!("gradle: the answer for key gradle/{KEY} was cut after ");
    assert!(line.contains(&want), "{line}");
    assert!(
        line.contains(&format!(
            " bytes written, of a {}-byte body and its head: ",
            64 << 20
        )),
        "{line}"
    );
    line.to_string()
}

/// The bytes a cut answer's line says were written.
pub(super) fn written(line: &str) -> usize {
    let after = line.split("was cut after ").nth(1).unwrap();
    after.split(' ').next().unwrap().parse().unwrap()
}

/// An answer the client cuts by closing mid-body is one line too, its bytes its own and not the whole answer before it
/// on the connection, and moves no count: the hit was counted as it was answered. The real 30 s write wait, so only the
/// close ends it within the line's 10 s.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_the_client_cuts_is_one_line_and_moves_no_count() {
    let r = Rig::new("client-cuts").await;
    let artifact = vec![0x1f; 64 << 20];
    assert_eq!(r.ask("PUT", &at(KEY), &artifact).await.status, 201);
    let mut c = r.conn().await;
    c.send(&request("GET", &at(KEY), b"", &[auth()])).await;
    assert_eq!(
        c.reply(false).await.body.len(),
        artifact.len(),
        "read whole"
    );
    c.send(&request("GET", &at(KEY), b"", &[auth()])).await;
    assert_eq!(c.reply(true).await.status, 200, "its head, then a close");
    let counted = r.tally().await;
    drop(c);
    let line = cut_line(&r).await;
    assert!(
        line.ends_with(": the client closed the connection"),
        "{line}"
    );
    assert!(written(&line) < artifact.len(), "{line}");
    assert_eq!(r.tally().await, counted);
}

/// A client without the secret makes the service write nothing: its 401 is never recorded for the cut line, so 100
/// that each reset before reading the answer leave no line, as a 401, a 400 or a 405 is never logged.
#[tokio::test(flavor = "multi_thread")]
async fn a_401_the_client_resets_writes_no_line() {
    let r = Rig::new("unauth-cut").await;
    for i in 0..100 {
        let mut s = std::net::TcpStream::connect(r.addr).unwrap();
        crate::tests::sys::reset_on_close(&s);
        s.write_all(&request("GET", &at(&format!("{i:032x}")), b"", &[]))
            .unwrap();
        drop(s);
    }
    // Every connection ended (the gauge counts each until it is joined, after its line), one 401 answered at least:
    // a reset before the server read the request leaves no request to answer.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let s = r.svc.snapshot().await.unwrap();
        if s.gradle_connections_open == 0 && s.gradle_unauthorized > 0 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the connections never ended: {s:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let log = fs::read_to_string(r.root.join("cas.log")).unwrap();
    assert!(!log.contains("was cut"), "{log}");
}
