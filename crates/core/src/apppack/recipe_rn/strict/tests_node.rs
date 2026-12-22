//! The property test against Node, the reference evaluation (ignored: Node is not on CI's runner). Over the mutants
//! of `tests_property.rs`, every text the reader reads whole is run by Node with its variables unset and set, and
//! what Node's config holds must be what the reader's values say, the folders it gives among them; over random
//! segments, each path function of strings gives Node's string.

use super::paths::path_call;
use super::posix;
use super::tests::accepted;
use super::tests_property::{mutants, SEEDS};
use super::value::Value;
use super::*;
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;

/// Node's run of each config (`node` on PATH): the config evaluated as the CLI does, in a fresh context with a stub
/// `require` that gives `path` alone, and an environment that records every read.
const HARNESS: &str = r#"
const fs = require('fs'), vm = require('vm'), path = require('path');
const cases = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));
const out = cases.map(({text, env}) => {
  const reads = new Set(); let unnamed = false; const requires = []; const resolves = [];
  const store = Object.assign(Object.create(null), env);
  const proxy = new Proxy(store, {
    get(t, k) { if (typeof k === 'string') reads.add(k); else unnamed = true; return t[k]; },
    has(t, k) { reads.add(String(k)); return k in t; },
    ownKeys(t) { unnamed = true; return Reflect.ownKeys(t); },
    getOwnPropertyDescriptor(t, k) { reads.add(String(k)); return Reflect.getOwnPropertyDescriptor(t, k); },
  });
  const proc = {env: proxy};
  const req = (m) => { requires.push(m); if (m === 'path' || m === 'node:path') return path.posix; throw new Error('require ' + m); };
  req.resolve = (m) => { resolves.push(m); return '/repo/node_modules/' + m; };
  const module = {exports: {}};
  const ctx = vm.createContext({module, exports: module.exports, require: req, process: proc, __dirname: '/repo/app',
                                __filename: '/repo/app/react-native.config.js'});
  try { vm.runInContext('(function () {\n' + text + '\n})()', ctx, {timeout: 1000}); }
  catch (e) { return {threw: String(e && e.message || e)}; }
  const c = module.exports, ios = c && c.project && c.project.ios;
  const deps = c && c.dependencies && typeof c.dependencies === 'object' ? c.dependencies : {};
  const pod = (d) => d && typeof d === 'object' && d.platforms && d.platforms.ios ? d.platforms.ios.podspecPath : undefined;
  const folders = Object.values(deps).map((d) => d && typeof d === 'object' ? d.root : undefined)
    .concat(Object.values(deps).map(pod), [c && c.reactNativePath]).filter((f) => typeof f === 'string' && f !== '');
  return {sd: ios && typeof ios.sourceDir === 'string' ? ios.sourceDir : null, env: [...reads], unnamed, requires,
          resolves, deps: Object.keys(deps), folders};
});
fs.writeFileSync(process.argv[3], JSON.stringify(out));
"#;

/// A folder as an absolute path: absolute as it stands, else from the config's folder (`/repo/app`, where the reader
/// takes a relative one from), normalised, no trailing separator.
fn folder(p: &str) -> String {
    let abs = if p.starts_with('/') {
        p.to_string()
    } else {
        format!("/repo/app/{p}")
    };
    format!("/{}", posix::segments(&abs, false))
}

/// Node's answers over `cases` (a JSON array) by `script`, in a scratch folder.
fn node(name: &str, script: &str, cases: &[Json]) -> Vec<Json> {
    let dir = crate::tests::temp(name);
    std::fs::create_dir_all(&dir).expect("a folder");
    let (input, output, js) = (
        dir.join("cases.json"),
        dir.join("out.json"),
        dir.join("run.js"),
    );
    std::fs::write(&input, serde_json::to_string(cases).expect("json")).expect("the cases");
    std::fs::write(&js, script).expect("the script");
    let status =
        crate::one_spawn::status(std::process::Command::new("node").args([&js, &input, &output]))
            .expect("node");
    assert!(status.success());
    serde_json::from_str(&std::fs::read_to_string(&output).expect("node's answers")).expect("json")
}

/// Over `DRAFTVM_PROPERTY_COUNT` mutants (default 20 000) of seed `DRAFTVM_PROPERTY_SEED` (default 20261115): Node's
/// project.ios.sourceDir, the variables it read, what it required and resolved, the dependencies it named and every
/// folder it gives (a dependency's root and podspec, reactNativePath) must be what the reader's values say: each folder
/// one the reader placed, or in what is installed.
#[test]
#[ignore = "runs node, the reference evaluation"]
fn what_the_reader_reads_whole_node_evaluates_to_the_same_values() {
    let count =
        std::env::var("DRAFTVM_PROPERTY_COUNT").map_or(20_000, |c| c.parse().expect("a count"));
    let seed =
        std::env::var("DRAFTVM_PROPERTY_SEED").map_or(20_261_115, |s| s.parse().expect("a seed"));
    let mut runs = Vec::new();
    let texts: BTreeSet<String> = mutants(seed, count)
        .into_iter()
        .chain(SEEDS.iter().map(|s| s.to_string()))
        .collect();
    for text in texts {
        let r = read(&text);
        // Every seed is CommonJS and no mutation writes `export`, so each text runs as a CommonJS module (its tokens
        // are rendered apart: `module . exports`).
        if !accepted(&r) || text.contains("export default") {
            continue;
        }
        for value in [None, Some("1"), Some("")] {
            let env: BTreeMap<String, &str> = r
                .env
                .iter()
                .filter_map(|n| value.map(|v| (n.clone(), v)))
                .collect();
            runs.push((text.clone(), env));
        }
    }
    let cases: Vec<Json> = runs
        .iter()
        .map(|(t, e)| json!({"text": t, "env": e}))
        .collect();
    let out = node("strict-property", HARNESS, &cases);
    let (mut agreed, mut threw, mut folders) = (0, 0, 0);
    for ((text, _), got) in runs.iter().zip(&out) {
        if got.get("threw").is_some() {
            threw += 1;
            continue;
        }
        let r = read(text);
        assert_eq!(
            got["sd"].as_str(),
            r.source_dir.as_deref(),
            "sourceDir of {text:?}"
        );
        assert_eq!(got["unnamed"], false, "{text:?}");
        for name in got["env"].as_array().expect("reads") {
            assert!(
                r.env.contains(name.as_str().expect("a name")),
                "{name} read by {text:?}"
            );
        }
        for m in got["requires"].as_array().expect("requires") {
            assert!(
                matches!(m.as_str(), Some("path" | "node:path")),
                "{m} required by {text:?}"
            );
        }
        for m in got["resolves"].as_array().expect("resolves") {
            let spec = m.as_str().expect("a spec");
            let package = spec.strip_suffix("/package.json").unwrap_or("");
            assert!(r.resolves.contains(package), "{spec} resolved by {text:?}");
        }
        if let Some(names) = &r.dep_names {
            for d in got["deps"].as_array().expect("deps") {
                assert!(
                    names.contains(d.as_str().expect("a name")),
                    "{d} in {text:?}: {names:?}"
                );
            }
        }
        let placed: BTreeSet<String> = r
            .places
            .iter()
            .map(|(_, p)| match p {
                Place::Rel(p) | Place::Abs(p) => folder(p),
            })
            .collect();
        for f in got["folders"].as_array().expect("folders") {
            let at = folder(f.as_str().expect("a folder"));
            folders += 1;
            assert!(
                at.starts_with("/repo/node_modules/") || placed.contains(&at),
                "the folder {at} of {text:?} is none the reader placed: {placed:?}"
            );
        }
        agreed += 1;
    }
    println!(
        "PROPERTY seed {seed}, {count} mutants: {} runs of {} distinct texts read whole, {agreed} agreed with Node \
         ({folders} folders placed), {threw} threw in Node",
        runs.len(),
        runs.len() / 3
    );
    assert!(agreed > 1000, "{agreed}");
}

/// Node's posix `path` over each case's arguments, null where the answer needs the working folder.
const PATHS: &str = r#"
const fs = require('fs'), path = require('path').posix;
const cases = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));
fs.writeFileSync(process.argv[3], JSON.stringify(cases.map(({f, args}) => {
  const cwd = (f === 'resolve' && !args.some((a) => a.startsWith('/')))
    || (f === 'relative' && args[0] !== args[1] && !(args[0].startsWith('/') && args[1].startsWith('/')));
  return cwd ? null : path[f](...args);
})));
"#;

/// Over `DRAFTVM_PATH_COUNT` calls (default 200 000) of seed `DRAFTVM_PROPERTY_SEED`, each path function the reader
/// evaluates, of random segments (absolute ones, '', '.', '..', trailing separators, doubled ones), gives Node's string.
#[test]
#[ignore = "runs node, the reference evaluation"]
fn each_path_function_of_random_strings_gives_what_node_gives() {
    let count =
        std::env::var("DRAFTVM_PATH_COUNT").map_or(200_000, |c| c.parse().expect("a count"));
    let seed: u64 =
        std::env::var("DRAFTVM_PROPERTY_SEED").map_or(20_261_115, |s| s.parse().expect("a seed"));
    const SEGMENTS: [&str; 16] = [
        "", ".", "..", "/", "a", "b/", "/x", "x/..", "../y", "a//b", "/a/b/", "..a", "./c", "//",
        "b.js", ".js",
    ];
    let mut state = seed | 1;
    let mut below = |n: usize| {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        (state.wrapping_mul(0x2545_f491_4f6c_dd1d) % n as u64) as usize
    };
    let cases: Vec<Json> = (0..count)
        .map(|_| {
            let (f, n) = [
                ("join", 1 + below(4)),
                ("resolve", 1 + below(4)),
                ("dirname", 1),
                ("basename", 1 + below(2)),
                ("relative", 2),
            ][below(5)];
            let args: Vec<String> = (0..n)
                .map(|_| (0..1 + below(3)).map(|_| SEGMENTS[below(16)]).collect())
                .collect();
            json!({"f": f, "args": args})
        })
        .collect();
    let out = node("strict-paths", PATHS, &cases);
    for (case, want) in cases.iter().zip(&out) {
        let f = case["f"].as_str().expect("a function");
        let args: Vec<Value> = case["args"]
            .as_array()
            .expect("arguments")
            .iter()
            .map(|a| Value::Str(a.as_str().expect("a string").to_string()))
            .collect();
        let got = match path_call(f, &args) {
            Some(Value::Str(s)) => Some(s),
            Some(Value::Unknown) => None,
            other => panic!("path.{f}{args:?}: {other:?}"),
        };
        assert_eq!(got.as_deref(), want.as_str(), "path.{f}{args:?}");
    }
    println!("PATHS seed {seed}: {count} calls agreed with Node");
}
