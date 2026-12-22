//! The `cas-stats` verb, `cas-stats --socket <path> [--json]`: asks a running `cas` service for its `Stats` once and prints
//! them as the `key=value` line the service's status line carries, or as one JSON object. Read-only.

use crate::client::stats;
use crate::rpc::counts::StatsReply;
use crate::service::stats_fields;
use std::error::Error;
use std::path::PathBuf;

const USAGE: &str = "cas-stats --socket <path> [--json]";

pub(super) fn main(prog: &str, a: &[String]) -> Result<(), Box<dyn Error>> {
    let (socket, json) = parse(prog, a)?;
    let reply = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(stats(&socket))
        .ok_or_else(|| format!("no answer from {} within 1 s", socket.display()))?;
    println!("{}", render(&reply, json)?);
    Ok(())
}

/// The socket path, and whether `--json` was given.
fn parse(prog: &str, a: &[String]) -> Result<(PathBuf, bool), String> {
    let usage = super::usage(prog, USAGE);
    let mut socket = None;
    let mut json = false;
    let mut it = a.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--socket" => socket = it.next().map(PathBuf::from),
            "--json" => json = true,
            other => return Err(format!("unknown argument {other}\n{usage}")),
        }
    }
    Ok((
        socket.ok_or_else(|| format!("--socket is missing\n{usage}"))?,
        json,
    ))
}

fn render(r: &StatsReply, json: bool) -> Result<String, serde_json::Error> {
    if json {
        serde_json::to_string(r)
    } else {
        Ok(stats_fields(r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(a: &[String]) -> Result<(PathBuf, bool), String> {
        super::parse(crate::cli::PROGRAM.name, a)
    }

    fn argv(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_socket_and_an_optional_json_flag() {
        assert_eq!(
            parse(&argv(&["--socket", "/s", "--json"])).unwrap(),
            ("/s".into(), true)
        );
        assert_eq!(
            parse(&argv(&["--socket", "/s"])).unwrap(),
            ("/s".into(), false)
        );
        for bad in [
            &[][..],
            &["--json"],
            &["--socket"],
            &["--socket", "/s", "-x"],
        ] {
            assert!(parse(&argv(bad))
                .unwrap_err()
                .contains("usage: draftvm-cache cas-stats"));
        }
    }

    /// The usage line's word is the caller's name.
    #[test]
    fn the_usage_line_names_the_caller() {
        assert_eq!(
            super::parse("x", &argv(&["-x"])).unwrap_err(),
            "unknown argument -x\nusage: x cas-stats --socket <path> [--json]"
        );
    }

    #[test]
    fn the_line_has_no_status_word_and_the_json_has_every_field() {
        let r = StatsReply {
            blobs: 3,
            rpc_p99_ms: 1.5,
            started_unix_ms: 7,
            refused_puts: 2,
            ..Default::default()
        };
        let line = render(&r, false).unwrap();
        assert!(line.starts_with("blobs=3 blob_bytes=0 "), "{line}");
        assert!(line.contains(" refused_puts=2 "), "{line}");
        let v: serde_json::Value = serde_json::from_str(&render(&r, true).unwrap()).unwrap();
        assert_eq!(
            (
                v["blobs"].as_u64(),
                v["rpc_p99_ms"].as_f64(),
                v["started_unix_ms"].as_u64(),
                v["refused_puts"].as_u64()
            ),
            (Some(3), Some(1.5), Some(7), Some(2))
        );
        assert_eq!(
            v.as_object().unwrap().len(),
            29,
            "19 of the RPCs' and the store's, 10 of Gradle's"
        );
        assert_eq!(v["gradle_hits"].as_u64(), Some(0));
    }
}
