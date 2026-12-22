//! A probe of a real checkout, run by hand and never by CI: what the key holds there and what a lookup costs. No build
//! and no record, so each lookup is against an empty store: `off` with its reason, or a miss under the key.
//!
//! `APPPACK_PROBE=<checkout> cargo test --release -p draftvm-cache-core apppack::tests::probe -- --ignored --nocapture`
//! prints one line per lookup (`APPPACK_PROBE_N` of them, 1 by default) with its time, their median and maximum,
//! then the recipe and how many rows the key was made from, why the whole tree is keyed when it is, the iOS folders
//! and each rule's row count; `APPPACK_PROBE_ROWS=<file>` also writes those rows there, `path TAB id TAB kind` each.

use crate::apppack::testrepo::{ns, target};
use crate::apppack::*;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::time::Instant;

/// A decision in one line: `off <reason>: <detail>`, or the answer and its key.
fn answer(decision: &Decision) -> String {
    match decision {
        Decision::Off { reason, detail } => format!("off {}: {detail}", reason.as_str()),
        Decision::Always { key } => format!("always {key}"),
        Decision::Hit { pack } => format!("hit {}", pack.key),
        Decision::Miss { key, miss, .. } => format!("miss {} {key}", miss.as_str()),
    }
}

#[test]
#[ignore = "a probe of the checkout APPPACK_PROBE names, run by hand"]
fn probe_a_checkout() {
    let Some(checkout) = std::env::var_os("APPPACK_PROBE") else {
        eprintln!("APPPACK_PROBE names no checkout: nothing probed");
        return;
    };
    let n = std::env::var("APPPACK_PROBE_N")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(1)
        .max(1);
    let store = crate::tests::temp("ap-probe");
    let _ = fs::remove_dir_all(&store);
    let packs = AppPacks::open(&store).expect("the store");
    let (ns, target) = (ns(), target());
    let req = Request {
        ns: &ns,
        toolchain: "tools",
        target: &target,
        checkout: Path::new(&checkout),
        always: false,
        env: &process_env,
    };
    let mut ms = Vec::with_capacity(n);
    for i in 0..n {
        let start = Instant::now();
        let decision = packs.decide(&req);
        let took = start.elapsed().as_secs_f64() * 1000.0;
        ms.push(took);
        println!("lookup {i} {took:.1} ms {}", answer(&decision));
    }
    ms.sort_by(f64::total_cmp);
    let median = (ms[(n - 1) / 2] + ms[n / 2]) / 2.0;
    println!(
        "lookups {n}: min {:.1} ms, median {median:.1} ms, max {:.1} ms",
        ms[0],
        ms[n - 1]
    );
    match packs.keyed(&req) {
        Ok((manifest, keyed)) => {
            println!(
                "recipe {} key {} from {} rows; the manifest holds {}",
                keyed.recipe.as_str(),
                keyed.key,
                keyed.inputs.len(),
                manifest.rows.len()
            );
            // The recipe's rules over the same rows and reads as the key, for what `Keyed` does not keep: why.
            let read = |p: &str| key::read_bounded(&manifest.root.join(p), p);
            match recipe_rn::select(&manifest.rows, &read) {
                Ok(chosen) => {
                    let because = chosen.tree_because.as_deref().unwrap_or("-");
                    println!("tree because: {because}");
                    println!("ios folders: {:?}", chosen.ios_dirs);
                    println!("native packages: {}", chosen.native_packages.len());
                    for (rule, paths) in &chosen.rules {
                        println!("rule {rule}: {} rows", paths.len());
                    }
                }
                Err(why) => println!("recipe RN refused: {why}"),
            }
            if let Some(file) = std::env::var_os("APPPACK_PROBE_ROWS") {
                let mut out = String::new();
                for row in &keyed.inputs {
                    let _ = writeln!(out, "{}\t{}\t{}", row.path, row.id, row.mode.kind());
                }
                fs::write(&file, out).expect("the rows file");
            }
        }
        Err((reason, detail)) => println!("off {}: {detail}", reason.as_str()),
    }
    let _ = fs::remove_dir_all(&store);
}
