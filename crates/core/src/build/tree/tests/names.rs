//! What names the kept tree: an argument (`names`, the tree's `marks` in each spelling) or a file a build service holds
//! open (`holds`, `serves`).

use crate::build::tree::{holds, marks, names, serves};
use std::path::Path;

#[test]
fn an_argument_names_the_tree_by_its_build_folder_or_as_the_tree_itself_or_an_aside() {
    let marks = [b"/t/Build/".to_vec()];
    assert!(names(b"clang\0-o\0/t/Build/x.o\0", &marks));
    assert!(!names(b"tail\0/t/draftvm-build.log\0", &marks));
    assert!(!names(b"x\0/t/\0Build/\0", &marks), "split mark");
    assert!(names(b"find\0/t\0-flags\0", &marks), "the tree itself");
    assert!(names(b"find\0/t.cut-1/Index.noindex\0", &marks), "an aside");
    assert!(
        !names(b"x\0/t.lock\0/tx\0", &marks),
        "its lock, a tree beside"
    );
    assert!(
        !names(b"x\0y\0", &[b"/Build/".to_vec()]),
        "a mark of no tree"
    );
    assert!(
        !names(b"clang\0/u/Build/x.o\0", &[b"/Build/".to_vec()]),
        "a mark of no tree names no build's tools"
    );
    assert!(holds(&[b"/t/Build".to_vec()], &marks), "Build dir fd");
    assert!(holds(&[b"/t/Build/build.db".to_vec()], &marks));
    assert!(!holds(&[b"/t/Build2/build.db".to_vec()], &marks));
    assert!(!holds(&[b"/x".to_vec()], &[vec![]]), "an empty mark");
    assert!(
        !holds(&[b"/Build/x.db".to_vec()], &[b"/Build/".to_vec()]),
        "a mark of no tree holds nothing, not even a path under it"
    );
}

#[test]
fn a_tree_under_private_is_also_named_as_xcode_spells_it() {
    let m = marks(Path::new("/private/var/folders/x/T/r/derived/l/a/27B52"));
    assert!(m.contains(&b"/private/var/folders/x/T/r/derived/l/a/27B52/Build/".to_vec()));
    assert!(m.contains(&b"/var/folders/x/T/r/derived/l/a/27B52/Build/".to_vec()));
    assert!(names(
        b"clang\0-o\0/var/folders/x/T/r/derived/l/a/27B52/Build/s1.o\0",
        &m
    ));
    let uncanon = marks(Path::new("/tmp/nonexistent-dv-tree/27B52/"));
    assert!(uncanon.contains(&b"/tmp/nonexistent-dv-tree/27B52/Build/".to_vec()));
    assert!(uncanon.contains(&b"/private/tmp/nonexistent-dv-tree/27B52/Build/".to_vec()));
    let data = marks(Path::new("/System/Volumes/Data/Users/u/derived/l/a/27B52"));
    assert!(data.contains(&b"/Users/u/derived/l/a/27B52/Build/".to_vec()));
    let data_tmp = marks(Path::new(
        "/System/Volumes/Data/private/tmp/r/derived/l/a/27B52",
    ));
    assert!(data_tmp.contains(&b"/private/tmp/r/derived/l/a/27B52/Build/".to_vec()));
    assert!(data_tmp.contains(&b"/tmp/r/derived/l/a/27B52/Build/".to_vec()));
    assert!(names(
        b"clang\0-o\0/tmp/r/derived/l/a/27B52/Build/s1.o\0",
        &data_tmp
    ));
    let data_var = marks(Path::new(
        "/System/Volumes/Data/private/var/folders/x/T/r/27B52",
    ));
    assert!(data_var.contains(&b"/var/folders/x/T/r/27B52/Build/".to_vec()));
    assert_eq!(
        marks(Path::new("/Users/u/.draftvm/cache/derived/l/a/27B52")).len(),
        1
    );
    assert_eq!(marks(Path::new("/private/varx/d")).len(), 1);
}

#[test]
fn a_build_service_is_known_by_its_programs_name() {
    let xcode = b"/Applications/Xcode-27.2.0.app/Contents/SharedFrameworks/SwiftBuild.framework/Versions/A/PlugIns/SWBBuildService.bundle/Contents/MacOS/SWBBuildService\0";
    assert!(serves(xcode));
    assert!(serves(b"SWBBuildService\0"));
    assert!(!serves(b"/x/SWBBuildService.bundle/run\0SWBBuildService\0"));
    assert!(!serves(b"/x/NotSWBBuildService\0"));
}
