//! The kept tree's list of what moved during its last builds, and the hashes taken from it before the next build.

use super::*;
use crate::tests::scratch;

const PLANTED: &str = ".env.planted\n";

/// A checkout and a kept tree beside it, canonical, and a header in the checkout holding `PLANTED`.
fn tree(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let d = scratch(name).canonicalize().unwrap();
    let (ws, kept) = (d.join("ws"), d.join("kept"));
    fs::create_dir_all(&kept).unwrap();
    let real = file(&ws.join("Real.h"));
    (ws, kept, real)
}

fn file(path: &Path) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, PLANTED).unwrap();
    path.to_path_buf()
}

fn listed(kept: &Path) -> String {
    fs::read_to_string(kept.join(LIST)).unwrap_or_default()
}

/// The list keeps the files of the builds before this one after its own, so a file one build moved stays listed
/// while another build moves another; at most 64 are kept; a list with a line that is neither absolute nor a path of
/// names, or that is a link, is no list, and none moved and none listed leaves none.
#[test]
fn the_list_keeps_earlier_builds_files_after_this_builds_and_a_bad_list_is_none() {
    let d = scratch("passed-list").canonicalize().unwrap();
    let (a, b) = (file(&d.join("wt-a/Maps.h")), file(&d.join("wt-b/Maps.h")));
    let kept = d.join("kept");
    fs::create_dir_all(&kept).unwrap();
    Before::take(&kept, &d).list(&kept, std::slice::from_ref(&a));
    Before::take(&kept, &d).list(&kept, std::slice::from_ref(&b));
    assert_eq!(listed(&kept), "wt-b/Maps.h\nwt-a/Maps.h\n");
    let before = Before::take(&kept, &d);
    assert!(before.same(&a) && before.same(&b));
    fs::write(&a, "other").unwrap();
    assert!(!before.same(&a), "other bytes");
    let many: Vec<PathBuf> = (0..70).map(|i| d.join(format!("f{i}.h"))).collect();
    before.list(&kept, &many);
    assert_eq!(listed(&kept).lines().count(), 64);
    // 64 lines are a list, 65 none; a listed file past 1 MiB is not hashed.
    let listing = |n: usize| -> String {
        let others: String = many[..n]
            .iter()
            .map(|f| format!("{}\n", f.display()))
            .collect();
        format!("{others}{}\n", b.display())
    };
    fs::write(kept.join(LIST), listing(63)).unwrap();
    assert!(Before::take(&kept, &d).same(&b), "64 lines");
    fs::write(kept.join(LIST), listing(64)).unwrap();
    assert!(!Before::take(&kept, &d).same(&b), "65 lines: no list");
    fs::write(kept.join(LIST), listing(0)).unwrap();
    fs::write(&b, vec![b'x'; (1 << 20) + 1]).unwrap();
    assert!(!Before::take(&kept, &d).same(&b), "past 1 MiB");
    fs::write(&b, vec![b'x'; 1 << 20]).unwrap();
    assert!(Before::take(&kept, &d).same(&b), "1 MiB");
    fs::write(kept.join(LIST), format!("{}\n../up.h\n", b.display())).unwrap();
    assert!(
        !Before::take(&kept, &d).same(&b),
        "a line of no names: no list"
    );
    fs::remove_file(kept.join(LIST)).unwrap();
    fs::write(d.join("elsewhere"), format!("{}\n", b.display())).unwrap();
    std::os::unix::fs::symlink(d.join("elsewhere"), kept.join(LIST)).unwrap();
    assert!(!Before::take(&kept, &d).same(&b), "a link: no list");
    fs::remove_file(kept.join(LIST)).unwrap();
    Before::default().list(&kept, &[]);
    assert!(!kept.join(LIST).exists());
}

/// A file under the checkout is listed by its path from the checkout's root and hashed under the root of the build
/// that reads the list, so another clone of the repo at another path finds its own file listed; a file outside the
/// checkout keeps its absolute path.
#[test]
fn a_file_under_the_checkout_is_listed_from_its_root_and_read_under_the_next_builds() {
    let d = scratch("list-clones").canonicalize().unwrap();
    let (one, two) = (d.join("one"), d.join("two"));
    let (mine, theirs) = (file(&one.join("ios/Maps.h")), file(&two.join("ios/Maps.h")));
    let outside = file(&d.join("opt/tool.h"));
    let kept = d.join("kept");
    fs::create_dir_all(&kept).unwrap();
    Before::take(&kept, &one).list(&kept, &[mine.clone(), outside.clone()]);
    assert_eq!(
        listed(&kept),
        format!("ios/Maps.h\n{}\n", outside.display())
    );
    let before = Before::take(&kept, &two);
    assert!(before.same(&theirs) && before.same(&outside));
    assert!(
        !before.same(&mine),
        "the other clone's file is not this build's"
    );
}

/// A moved path holding a line break is left out: written as it is it would read back as other lines, here one of no
/// names (`\n`) or one the list refuses (`\r`), and the whole list would be none.
#[test]
fn a_moved_path_holding_a_line_break_is_left_out_of_the_list() {
    let (ws, kept, real) = tree("list-breaks");
    let broken = [ws.join("x\n../y.h"), ws.join("a\r.h"), real.clone()];
    Before::take(&kept, &ws).list(&kept, &broken);
    assert_eq!(listed(&kept), "Real.h\n");
    assert!(Before::take(&kept, &ws).same(&real));
}

/// A line holding `\0` or `\r` makes the list none, as any line it cannot take does.
#[test]
fn a_listed_line_holding_a_nul_or_a_carriage_return_is_no_list() {
    let (ws, kept, real) = tree("list-refused");
    fs::write(kept.join(LIST), format!("{}\n", real.display())).unwrap();
    assert!(
        Before::take(&kept, &ws).same(&real),
        "the list without them"
    );
    for bad in ["/x\0y.h", "/x\ry.h"] {
        fs::write(kept.join(LIST), format!("{}\n{bad}\n", real.display())).unwrap();
        assert!(!Before::take(&kept, &ws).same(&real), "{bad:?}");
    }
}

/// A listed file the build reads through a link (CocoaPods' public headers) is hashed where it leads: the same bytes
/// through the link are the same, other bytes there are not.
#[test]
fn a_listed_link_is_hashed_where_it_leads() {
    let (ws, kept, real) = tree("list-link");
    let link = ws.join("Headers/Public/Real.h");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    Before::take(&kept, &ws).list(&kept, std::slice::from_ref(&link));
    assert_eq!(listed(&kept), "Headers/Public/Real.h\n");
    let before = Before::take(&kept, &ws);
    assert!(before.same(&link), "the same bytes through the link");
    fs::write(&real, "#define OTHER 1\n").unwrap();
    assert!(!before.same(&link), "other bytes through the link");
}

/// A file listed by its absolute path (a build with no lookup took the container's folder for the root) is one with
/// its path from a later build's root: listed once, from that root, whether this build moved it or not.
#[test]
fn a_file_listed_in_both_forms_is_listed_once_from_the_root() {
    let (ws, kept, real) = tree("list-forms");
    fs::write(kept.join(LIST), format!("{}\n", real.display())).unwrap();
    Before::take(&kept, &ws).list(&kept, std::slice::from_ref(&real));
    assert_eq!(listed(&kept), "Real.h\n", "moved again");
    fs::write(kept.join(LIST), format!("{}\nReal.h\n", real.display())).unwrap();
    let other = file(&ws.join("Other.h"));
    Before::take(&kept, &ws).list(&kept, &[other]);
    assert_eq!(
        listed(&kept),
        "Other.h\nReal.h\n",
        "listed before in both forms"
    );
}

/// The checkout's root is taken where it leads, as `build.db` names paths: a build handed a link to its checkout
/// still lists a file under it by its path from the root.
#[test]
fn a_checkout_reached_through_a_link_is_taken_where_it_leads() {
    let (ws, kept, real) = tree("list-root-link");
    let link = kept.with_file_name("ws-link");
    std::os::unix::fs::symlink(&ws, &link).unwrap();
    Before::take(&kept, &link).list(&kept, std::slice::from_ref(&real));
    assert_eq!(listed(&kept), "Real.h\n");
}

/// A file this build moved that the last build listed too is listed once.
#[test]
fn a_file_moved_again_is_listed_once() {
    let (ws, kept, real) = tree("list-once");
    let other = file(&ws.join("Other.h"));
    Before::take(&kept, &ws).list(&kept, &[real.clone(), other]);
    Before::take(&kept, &ws).list(&kept, std::slice::from_ref(&real));
    assert_eq!(listed(&kept), "Real.h\nOther.h\n");
}
