//! A node as the path the build really read (`normal`).

use super::super::normal;
use super::CanonicalOrMake;
use std::fs;

/// A node with no `.`, `..` or empty component is itself, as written, with nothing asked of the disk; one with them
/// is the path they lead to, a `..` after a link taken from the link's real folder; a name before a `..` that is not
/// there is no input; a relative node is itself.
#[test]
fn a_plain_node_is_itself_and_one_with_dots_is_where_they_lead() {
    let top = crate::tests::temp("learned-normal").canonicalize_or_make();
    fs::create_dir_all(top.join("real/sub")).expect("the folders");
    std::os::unix::fs::symlink(top.join("real/sub"), top.join("link")).expect("the link");
    let at = |rel: &str| format!("{}/{rel}", top.display());
    assert_eq!(normal(&at("real/sub/")), Some(at("real/sub/")));
    assert_eq!(normal(&at("none/x.h")), Some(at("none/x.h")));
    assert_eq!(normal(&at("real/sub/../x.h")), Some(at("real/x.h")));
    assert_eq!(normal(&at("link/../x.h")), Some(at("real/x.h")));
    assert_eq!(normal(&at("real/./x.h")), Some(at("real/x.h")));
    assert_eq!(normal(&at("real//x.h")), Some(at("real/x.h")));
    assert_eq!(normal(&at("none/../x.h")), None);
    assert_eq!(normal("rel/../x.h"), Some("rel/../x.h".to_string()));
}
