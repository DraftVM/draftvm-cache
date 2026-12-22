//! The database's query: what it leaves out, and its rows read back.

use super::super::{nodes, parse_nodes, rows, BUILD_DB};
use super::CanonicalOrMake;
use crate::apppack::testrepo::build_db;
use std::fs;

/// The query leaves in the database only rows `keep` drops whatever the roots: a mapped root, and a node under any
/// `Build/Intermediates.noindex/` or `Build/Products/` that `normal` leaves as it is. One with a `..`, a `.` or an empty
/// component there is printed, since `normal` can take it out of that folder; and `limit` bounds what is printed. The
/// one row left out that `keep` would pass is such a folder's own node in directory form, a folder, which no reader
/// takes.
#[test]
fn the_query_leaves_out_only_rows_the_filter_drops_whatever_the_roots() {
    let top = crate::tests::temp("learned-query").canonicalize_or_make();
    let (ws, derived) = (top.join("ws"), top.join("cache/derived/l/r/27B52"));
    let products = ws.join("other/Build/Products");
    fs::create_dir_all(&products).expect("a products folder");
    let node = |p: &str| format!("N{p}");
    let (p, w) = (products.display(), ws.display());
    build_db(
        &derived,
        &[
            node("/^src/Pods/A/a.h"),
            node(&format!("{p}/Debug-iphonesimulator/a.h")),
            node(&format!("{p}/")),
            node(&format!("{w}/other/Build/Intermediates.noindex/b.o")),
            node(&format!("{p}/../kept.h")),
            node(&format!("{p}/./dot.h")),
            node(&format!("{p}//empty.h")),
            node(&format!("{w}/src/a.h")),
        ],
    );
    let db = derived.join(BUILD_DB);
    assert_eq!(
        nodes(&db),
        Ok(vec![
            format!("{w}/other/Build/kept.h"),
            format!("{p}/dot.h"),
            format!("{p}/empty.h"),
            format!("{w}/src/a.h"),
        ])
    );
    assert_eq!(rows(&db, Some(1)).map(|n| n.len()), Ok(1));
}

#[test]
fn the_query_s_rows_are_hex_paths_and_anything_else_is_refused() {
    assert_eq!(
        parse_nodes(b"2F612F62\n2F63\n"),
        Some(vec!["/a/b".to_string(), "/c".to_string()])
    );
    assert_eq!(parse_nodes(b"2f612F62\n"), Some(vec!["/a/b".to_string()]));
    assert_eq!(parse_nodes(b""), Some(vec![]));
    assert_eq!(parse_nodes(b"2F6\n"), None);
    assert_eq!(parse_nodes(b"zz\n"), None);
    assert_eq!(parse_nodes(b"2G\n"), None);
    assert_eq!(parse_nodes(b"FF\n"), None);
    assert_eq!(parse_nodes(b"\xff\n"), None);
    assert_eq!(parse_nodes(b"2F61\n\n"), None);
}
