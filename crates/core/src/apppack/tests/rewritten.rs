//! An installed file the build rewrites with the same bytes is learned by its hash from the second build on: a
//! dependency's script phase that writes a generated header under `node_modules/` on every build (a maps library on a
//! real app) refused every record. The list the refused build leaves is advice: other bytes, a file not listed, or
//! one that cannot be hashed are refused as before, and a list that does not read is none.

use super::*;
use crate::apppack::learned::kept_list::{FILES_MAX, FILE_MAX};
use crate::apppack::learned::rewritten::LIST;
use std::os::unix::fs::symlink;

const HEADER: &str = "node_modules/maps/ios/Generated.h";
const BYTES: &str = "#define MAPS_GOOGLE 0\n";

fn refused(file: &str) -> Recorded {
    Recorded::Skipped {
        why: format!("{file} changed after the build started"),
    }
}

/// A rig whose build reads `files`, each installed under `node_modules/` with `BYTES`.
fn rig_reading(name: &str, files: &[&str]) -> Rig {
    let rig = Rig::new(name);
    for file in files {
        rig.repo.write(file, BYTES);
    }
    let nodes: Vec<String> = files.iter().map(|f| rig.node(f)).collect();
    build_db(&rig.derived, &nodes);
    rig
}

/// One build of the rig's checkout: the lookup, the step before xcodebuild, then `during` as the build's script
/// phases run, then the record.
fn build(rig: &Rig, during: impl FnOnce()) -> Recorded {
    let key = rig.miss();
    rig.packs.before_build(&key, &rig.derived);
    let started = build_start();
    during();
    rig.record_at(&key, started)
}

/// What the script phase does: the file written again with the bytes it holds.
fn rewrite(rig: &Rig, file: &str) {
    let path = rig.repo.dir.join(file);
    let bytes = fs::read(&path).expect("the file");
    fs::write(&path, bytes).expect("rewritten");
}

/// A step of a case: before the build or during it.
type Step<'a> = Box<dyn Fn() + 'a>;

fn listed(rig: &Rig) -> Option<String> {
    fs::read_to_string(rig.derived.join(LIST)).ok()
}

fn stored(recorded: &Recorded) -> bool {
    matches!(recorded, Recorded::Stored)
}

/// The real app's shape: build 1 is refused and lists the header, build 2 compares its bytes before and after and
/// stores the pack with the header kept by its hash, a JavaScript edit is then a hit, and the header changed outside
/// a build (other bytes from a reinstall or a hand edit) is a miss that names it.
#[test]
fn an_installed_header_a_script_rewrites_with_the_same_bytes_is_kept_by_its_hash_from_the_second_build(
) {
    let rig = rig_reading("rw-maps", &[HEADER]);
    assert_eq!(build(&rig, || rewrite(&rig, HEADER)), refused(HEADER));
    assert_eq!(listed(&rig).as_deref(), Some(&*format!("{HEADER}\n")));
    let second = build(&rig, || rewrite(&rig, HEADER));
    assert!(stored(&second), "{second:?}");
    rig.repo.write("src/App.tsx", "app 2");
    rewrite(&rig, HEADER);
    assert!(
        rig.is_hit(),
        "times that moved after the record are no miss"
    );
    rig.repo.write(HEADER, "#define MAPS_GOOGLE 1\n");
    let (_, miss, _) = rig.missed();
    let Miss::LearnedChanged { changed, .. } = miss else {
        panic!("not a learned change: {miss:?}");
    };
    assert_eq!(changed.names, [HEADER]);
}

/// The list cannot smuggle a file past the record: a listed file that holds other bytes after the build than
/// before it is refused, and listed again, so the build after it compares again.
#[test]
fn a_listed_file_that_gets_other_bytes_during_the_build_is_refused() {
    let rig = rig_reading("rw-smuggle", &[HEADER]);
    build(&rig, || rewrite(&rig, HEADER));
    let other = || rig.repo.write(HEADER, "#define MAPS_GOOGLE 1\n");
    assert_eq!(build(&rig, other), refused(HEADER));
    assert_eq!(listed(&rig).as_deref(), Some(&*format!("{HEADER}\n")));
    assert!(stored(&build(&rig, || rewrite(&rig, HEADER))));
}

/// A file whose times moved and that the list did not name is refused and joins the list; a listed file the next
/// build does not rewrite leaves it.
#[test]
fn a_file_not_listed_is_refused_and_listed_and_one_not_rewritten_leaves_the_list() {
    let second_header = "node_modules/maps/ios/Other.h";
    let rig = rig_reading("rw-join", &[HEADER, second_header]);
    build(&rig, || rewrite(&rig, HEADER));
    let both = || {
        rewrite(&rig, HEADER);
        rewrite(&rig, second_header);
    };
    assert_eq!(build(&rig, both), refused(second_header));
    assert_eq!(
        listed(&rig).as_deref(),
        Some(&*format!("{HEADER}\n{second_header}\n"))
    );
    assert!(stored(&build(&rig, || rewrite(&rig, HEADER))));
    assert_eq!(listed(&rig).as_deref(), Some(&*format!("{HEADER}\n")));
}

/// A list that does not read is no list, its good lines too: one beside a path that is absolute or climbs or bytes
/// that are no text, more than `FILES_MAX` lines, a link or a FIFO in its place (which must not block). Each build is
/// refused as the first.
#[test]
fn a_list_that_does_not_read_is_no_list() {
    let rig = rig_reading("rw-advice", &[HEADER]);
    let list = rig.derived.join(LIST);
    let absolute = format!("{HEADER}\n{}\n", rig.repo.dir.join(HEADER).display());
    let many: String = (0..=FILES_MAX).map(|_| format!("{HEADER}\n")).collect();
    let target = rig.root.join("list-elsewhere");
    fs::write(&target, format!("{HEADER}\n")).expect("a list elsewhere");
    let plants: [Box<dyn Fn()>; 6] = [
        Box::new(|| fs::write(&list, &absolute).expect("planted")),
        Box::new(|| fs::write(&list, format!("{HEADER}\nnode_modules/../x.h\n")).expect("planted")),
        Box::new(|| {
            fs::write(&list, [HEADER.as_bytes(), b"\n\xff\xfe\n"].concat()).expect("planted")
        }),
        Box::new(|| fs::write(&list, &many).expect("planted")),
        Box::new(|| symlink(&target, &list).expect("planted")),
        Box::new(|| {
            let fifo =
                std::ffi::CString::new(list.as_os_str().as_encoded_bytes()).expect("a C path");
            // SAFETY: mkfifo(2) with a NUL-terminated path this test owns.
            assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        }),
    ];
    for (i, plant) in plants.iter().enumerate() {
        let _ = fs::remove_file(&list);
        plant();
        assert_eq!(
            build(&rig, || rewrite(&rig, HEADER)),
            refused(HEADER),
            "plant {i}"
        );
    }
}

/// A listed file that cannot be hashed before or after the build is refused: gone before it and made during it, a
/// link before it, made a link during it, or over `FILE_MAX`.
#[test]
fn a_listed_file_that_cannot_be_hashed_is_refused() {
    let rig = rig_reading("rw-unhashed", &[HEADER]);
    let path = rig.repo.dir.join(HEADER);
    let elsewhere = rig.root.join("Generated.h");
    fs::write(&elsewhere, BYTES).expect("a file elsewhere");
    let cases: [(&str, Step, Step); 4] = [
        (
            "gone before",
            Box::new(|| fs::remove_file(&path).expect("gone")),
            Box::new(|| fs::write(&path, BYTES).expect("made")),
        ),
        (
            "a link before",
            Box::new(|| {
                fs::remove_file(&path).expect("gone");
                symlink(&elsewhere, &path).expect("a link");
            }),
            Box::new(|| {
                fs::remove_file(&path).expect("gone");
                fs::write(&path, BYTES).expect("made");
            }),
        ),
        (
            "a link after",
            Box::new(|| {}),
            Box::new(|| {
                fs::remove_file(&path).expect("gone");
                symlink(&elsewhere, &path).expect("a link");
            }),
        ),
        (
            "over the bound",
            Box::new(|| fs::write(&path, vec![b'x'; FILE_MAX as usize + 1]).expect("big")),
            Box::new(|| rewrite(&rig, HEADER)),
        ),
    ];
    for (case, before, during) in cases {
        let _ = fs::remove_file(&path);
        fs::write(&path, BYTES).expect("the header");
        fs::write(rig.derived.join(LIST), format!("{HEADER}\n")).expect("listed");
        before();
        let key = rig.miss();
        rig.packs.before_build(&key, &rig.derived);
        let started = build_start();
        during();
        assert_eq!(rig.record_at(&key, started), refused(HEADER), "{case}");
    }
}

/// The list is the kept tree's, not the key's: a native edit between the two builds is a new key, and its build
/// still compares what the last build of the tree listed.
#[test]
fn the_list_is_the_kept_trees_and_a_native_edit_keeps_it() {
    let rig = rig_reading("rw-tree", &[HEADER]);
    assert_eq!(build(&rig, || rewrite(&rig, HEADER)), refused(HEADER));
    rig.repo.write("ios/Podfile", "pod 2");
    rig.repo.commit();
    assert!(stored(&build(&rig, || rewrite(&rig, HEADER))));
}

/// A build that rewrites more files than a list holds leaves no list: the next build is refused as the first.
#[test]
fn more_rewritten_files_than_a_list_holds_leave_no_list() {
    let files: Vec<String> = (0..=FILES_MAX)
        .map(|i| format!("node_modules/maps/ios/G{i:02}.h"))
        .collect();
    let names: Vec<&str> = files.iter().map(String::as_str).collect();
    let rig = rig_reading("rw-bound", &names);
    let all = || names.iter().for_each(|f| rewrite(&rig, f));
    assert!(!stored(&build(&rig, all)));
    assert_eq!(listed(&rig), None);
    assert!(!stored(&build(&rig, all)));
}

/// After a fresh `pod install`: the first build rewrites a pod's header once, as CocoaPods' first build does, and
/// the maps header as every build does, and lists both; the second rewrites the maps header alone and compares it.
/// Packed from the second build, as without the maps library.
#[test]
fn after_a_pod_install_the_second_build_is_packed() {
    let pod = "ios/Pods/SDK/SDK.h";
    let rig = rig_reading("rw-pods", &[HEADER, pod]);
    rig.repo
        .write(".gitignore", "local.cfg\nnode_modules/\nPods/\n");
    rig.repo.commit();
    let first = || {
        rewrite(&rig, pod);
        rewrite(&rig, HEADER);
    };
    assert_eq!(build(&rig, first), refused(pod));
    assert_eq!(
        listed(&rig).as_deref(),
        Some(&*format!("{pod}\n{HEADER}\n"))
    );
    assert!(stored(&build(&rig, || rewrite(&rig, HEADER))));
    assert!(rig.is_hit());
}

/// A list of exactly `FILES_MAX` paths, long ones, is written and read back whole: the bound on the list's bytes
/// holds that many.
#[test]
fn a_list_of_the_most_files_is_written_and_read_back() {
    use crate::apppack::learned::rewritten::{listed, write};
    let derived = crate::tests::scratch("rw-most");
    let files: Vec<String> = (0..FILES_MAX)
        .map(|n| format!("node_modules/{}/{n}.h", "p".repeat(200)))
        .collect();
    write(&derived, &files);
    assert_eq!(listed(&derived), files);
}
