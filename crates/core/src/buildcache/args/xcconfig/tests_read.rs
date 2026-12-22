//! The xcconfig reader's files: where an include is found, a cycle, what Xcode fails, the bounds, and files that are
//! no regular file.

use super::*;
use crate::tests::scratch;

fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
    let p = dir.join(name);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, text).unwrap();
    p
}

/// A relative include is looked for in the includer's folder, then each folder above it in the chain, nearest first,
/// then the project folder; a bare name may be `<name>.xcconfig` (`#include "sub/inc"` resolved so on Xcode 27.2);
/// `<DEVELOPER_DIR>` is the build's; a missing `#include?` is nothing.
#[test]
fn includes_are_found_where_xcode_looks_for_them_and_read_in_place() {
    let d = scratch("xcc-find");
    let top = write(
        &d,
        "app/top.xcconfig",
        "A = 1\n#include \"sub/inc\"\n#include \"<DEVELOPER_DIR>/dev.xcconfig\"\n#include? \"gone.xcconfig\"\nZ = 9\n",
    );
    let inc = "B = 2\n#include \"sibling.xcconfig\"\n#include \"up.xcconfig\"\n#include \"proj.xcconfig\"\n";
    write(&d, "app/sub/inc.xcconfig", inc);
    write(&d, "app/sub/sibling.xcconfig", "C = near\n");
    write(&d, "app/sibling.xcconfig", "C = far\n"); // shadowed by the includer's own folder
    write(&d, "app/up.xcconfig", "D = 4\n");
    write(&d, "proj/proj.xcconfig", "E = 5\n");
    write(&d, "dev/dev.xcconfig", "F = 6\n");
    let r = read(&top, &d.join("proj"), &d.join("dev")).unwrap();
    let got: Vec<(String, String)> = r
        .assignments
        .into_iter()
        .map(|x| (x.name, x.value))
        .collect();
    let want: Vec<(String, String)> = [
        ("A", "1"),
        ("B", "2"),
        ("C", "near"),
        ("D", "4"),
        ("E", "5"),
        ("F", "6"),
        ("Z", "9"),
    ]
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .into();
    assert_eq!(got, want);
    assert!(r.notes.is_empty(), "{:?}", r.notes);
}

/// An absolute include may leave out `.xcconfig` too, but a file at the name itself comes first, and one with an
/// extension is never looked for again.
#[test]
fn an_absolute_include_takes_the_xcconfig_extension_only_when_the_name_is_missing() {
    let d = scratch("xcc-abs");
    write(&d, "bare.xcconfig", "B = ext\n");
    write(&d, "both", "C = itself\n");
    write(&d, "both.xcconfig", "C = ext\n");
    write(&d, "x.conf.xcconfig", "D = 1\n");
    let top = write(
        &d,
        "top.xcconfig",
        &format!(
            "#include \"{0}/bare\"\n#include \"{0}/both\"\n#include? \"{0}/x.conf\"\n",
            d.display()
        ),
    );
    let got: Vec<(String, String)> = read(&top, &d, &d)
        .unwrap()
        .assignments
        .into_iter()
        .map(|x| (x.name, x.value))
        .collect();
    assert_eq!(
        got,
        [
            ("B".to_string(), "ext".to_string()),
            ("C".to_string(), "itself".to_string())
        ]
    );
}

/// Xcode skips an include that would make a cycle, with a warning, and the build passes (BUILD SUCCEEDED): so does
/// the reader, once, with a note.
#[test]
fn a_file_that_includes_itself_is_read_once_with_a_note() {
    let d = scratch("xcc-cycle");
    let top = write(
        &d,
        "p.xcconfig",
        "C = $(inherited) x\n#include \"p.xcconfig\"\n#include \"q.xcconfig\"\nD = y\n",
    );
    write(&d, "q.xcconfig", "#include \"p.xcconfig\"\nQ = 1\n");
    let r = read(&top, &d, &d).unwrap();
    let names: Vec<&str> = r.assignments.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(names, ["C", "Q", "D"]);
    assert_eq!(r.notes.len(), 2, "{:?}", r.notes);
    assert!(
        r.notes[0].contains("p.xcconfig line 2: the #include of 'p.xcconfig' makes a cycle"),
        "{:?}",
        r.notes
    );
    // The same file through `..` or through a link is the same file, as Xcode compares them resolved.
    fs::create_dir_all(d.join("sub")).unwrap();
    let dots = write(
        &d,
        "dots.xcconfig",
        "#include \"sub/../dots.xcconfig\"\nX = 1\n",
    );
    std::os::unix::fs::symlink(d.join("dots.xcconfig"), d.join("alias.xcconfig")).unwrap();
    let linked = write(
        &d,
        "linked.xcconfig",
        "#include \"alias.xcconfig\"\nY = 1\n",
    );
    for (top, cycles) in [(&dots, 1), (&linked, 1)] {
        let r = read(top, &d, &d).unwrap();
        assert_eq!(r.notes.len(), cycles, "{top:?}: {:?}", r.notes);
    }
    write(&d, "loop.xcconfig", "#include \"alias2.xcconfig\"\nZ = 1\n");
    std::os::unix::fs::symlink(d.join("loop.xcconfig"), d.join("alias2.xcconfig")).unwrap();
    let r = read(&d.join("loop.xcconfig"), &d, &d).unwrap();
    assert_eq!((r.assignments.len(), r.notes.len()), (1, 1));
    // A file of self-includes makes a few notes and a count, not a line each.
    let many = write(
        &d,
        "many.xcconfig",
        &"#include \"many.xcconfig\"\n".repeat(100),
    );
    let r = read(&many, &d, &d).unwrap();
    assert_eq!(r.notes.len(), 9, "{:?}", r.notes);
    assert_eq!(r.notes[8], "92 more includes make a cycle and are skipped");
    // Eight make eight notes and no count.
    let eight = write(
        &d,
        "eight.xcconfig",
        &"#include \"eight.xcconfig\"\n".repeat(8),
    );
    assert_eq!(read(&eight, &d, &d).unwrap().notes.len(), 8);
}

/// What Xcode fails (`could not find included file`, `Unable to open file`, exit 65) the reader refuses, naming the
/// file and line.
#[test]
fn a_file_or_include_that_cannot_be_read_is_an_error_naming_it() {
    let d = scratch("xcc-missing");
    let top = write(&d, "m.xcconfig", "A = 1\n#include \"nope.xcconfig\"\n");
    let e = read(&top, &d, &d).unwrap_err();
    assert!(
        e.ends_with("m.xcconfig line 2: could not find the included file 'nope.xcconfig'"),
        "{e}"
    );
    let abs = write(
        &d,
        "abs.xcconfig",
        &format!("#include \"{}/gone.xcconfig\"\n", d.display()),
    );
    let e = read(&abs, &d, &d).unwrap_err();
    assert!(
        e.contains("abs.xcconfig line 1: the included file does not exist:"),
        "{e}"
    );
    let e = read(&d.join("no-such.xcconfig"), &d, &d).unwrap_err();
    assert!(e.contains("no-such.xcconfig cannot be read"), "{e}");
    let dir = write(&d, "dir.xcconfig", "#include? \"sub\"\n");
    fs::create_dir_all(d.join("sub")).unwrap(); // found, and a folder: optional excuses only a missing file
    assert!(read(&dir, &d, &d).unwrap_err().contains("cannot be read"));
    let bad = write(&d, "bad.xcconfig", "#include \"m2.xcconfig\"\n");
    write(&d, "m2.xcconfig", "X\n");
    assert!(read(&bad, &d, &d)
        .unwrap_err()
        .ends_with("m2.xcconfig line 1: expected a ‘=’, but found \\n"));
}

/// A chain of distinct files ends at `MAX_DEPTH`, and a few files that each include the next twice end at `MAX_BYTES`,
/// so no file an agent writes makes the read endless.
#[test]
fn a_deep_chain_or_a_doubling_one_is_refused_at_its_bound() {
    let d = scratch("xcc-bound");
    for k in 0..MAX_DEPTH {
        write(
            &d,
            &format!("{k}.xcconfig"),
            &format!("#include \"{}.xcconfig\"\nV{k} = 1\n", k + 1),
        );
    }
    write(&d, &format!("{MAX_DEPTH}.xcconfig"), "LAST = 1\n");
    let e = read(&d.join("0.xcconfig"), &d, &d).unwrap_err();
    assert!(
        e.ends_with(&format!("the includes nest deeper than {MAX_DEPTH} files")),
        "{e}"
    );
    write(&d, &format!("{}.xcconfig", MAX_DEPTH - 1), "LAST = 1\n"); // one shorter: the chain is read
    assert_eq!(
        read(&d.join("0.xcconfig"), &d, &d)
            .unwrap()
            .assignments
            .len(),
        MAX_DEPTH
    );
    // Each file including the next twice, 12 levels deep: 8,191 reads of tiny files, refused past the 256th.
    for k in 0..12 {
        let next = format!("#include \"d{}.xcconfig\"\n", k + 1);
        write(&d, &format!("d{k}.xcconfig"), &format!("{next}{next}"));
    }
    write(&d, "d12.xcconfig", "X = 1\n");
    let e = read(&d.join("d0.xcconfig"), &d, &d).unwrap_err();
    assert!(e.ends_with("it reads more than 256 files"), "{e}");
    // 256 reads are read, 257 are not: the file and 255 or 256 reads of one leaf.
    write(&d, "leaf.xcconfig", "L = 1\n");
    let include = "#include \"leaf.xcconfig\"\n";
    let at = write(&d, "at-cap.xcconfig", &include.repeat(255));
    assert_eq!(read(&at, &d, &d).unwrap().assignments.len(), 255);
    let past = write(&d, "past-cap.xcconfig", &include.repeat(256));
    assert!(read(&past, &d, &d).is_err());
    // The budget itself is read; one byte past it is not.
    let exact = format!("//{}\n", "x".repeat(MAX_BYTES - 3));
    let at = write(&d, "exact.xcconfig", &exact);
    assert_eq!(read(&at, &d, &d).unwrap().assignments, vec![]);
    let past = write(&d, "past.xcconfig", &format!("{exact} "));
    let e = read(&past, &d, &d).unwrap_err();
    assert!(e.ends_with("with its includes it passes 1 MiB"), "{e}");
}

/// A file the agent names that is no regular file is refused without waiting on it: a FIFO no one writes, a device.
/// A regular one is read only to one byte past the budget, so a huge file costs no more than the budget.
#[test]
fn a_fifo_or_a_device_is_refused_and_a_huge_file_read_only_to_the_budget() {
    use std::os::unix::ffi::OsStrExt;
    let d = scratch("xcc-special");
    let fifo = std::ffi::CString::new(d.join("fifo.xcconfig").as_os_str().as_bytes()).unwrap();
    // SAFETY: mkfifo(2) reads a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let top = write(&d, "top.xcconfig", "#include \"fifo.xcconfig\"\n");
    let e = read(&top, &d, &d).unwrap_err();
    assert!(
        e.ends_with("fifo.xcconfig cannot be read: not a regular file"),
        "{e}"
    );
    let e = read(Path::new("/dev/zero"), &d, &d).unwrap_err();
    assert!(
        e.ends_with("/dev/zero cannot be read: not a regular file"),
        "{e}"
    );
    let huge = d.join("huge.xcconfig");
    fs::File::create(&huge).unwrap().set_len(1 << 30).unwrap(); // sparse: no disk used
    assert_eq!(read_file(&huge).unwrap().len(), MAX_BYTES + 1);
    let e = read(&huge, &d, &d).unwrap_err();
    assert!(
        e.ends_with(&format!("passes {} MiB", MAX_BYTES >> 20)),
        "{e}"
    );
}

/// Two readings of Xcode 27.2 the reader matches: a name whose last part starts with a dot has an extension to Xcode
/// (`.base` is `base`), so `#include ".base"` never reads `.base.xcconfig` and fails the build without `.base`;
/// `/dev/null` reads as empty.
#[test]
fn a_dot_name_has_an_extension_and_dev_null_reads_as_empty() {
    let d = scratch("xcc-edges");
    let top = write(&d, "d1/top.xcconfig", "#include \".base\"\nQ = top\n");
    write(&d, "d1/.base.xcconfig", "FOO = with-ext\n");
    let e = read(&top, &d, &d).unwrap_err();
    assert!(
        e.ends_with("could not find the included file '.base'"),
        "{e}"
    );
    write(&d, "d1/.base", "FOO = dot\n");
    let got: Vec<(String, String)> = read(&top, &d, &d)
        .unwrap()
        .assignments
        .into_iter()
        .map(|x| (x.name, x.value))
        .collect();
    assert_eq!(
        got,
        [("FOO".into(), "dot".into()), ("Q".into(), "top".into())]
    );
    // a trailing dot is no extension to swift-build's legacy `fileExtension`: `base.` may name `base..xcconfig`
    let top = write(&d, "t1/top.xcconfig", "#include \"base.\"\n");
    write(&d, "t1/base..xcconfig", "FOO = trailing\n");
    assert_eq!(read(&top, &d, &d).unwrap().assignments[0].value, "trailing");
    let top = write(&d, "n1/top.xcconfig", "#include \"/dev/null\"\nQ = after\n");
    let r = read(&top, &d, &d).unwrap();
    assert_eq!(r.assignments.len(), 1);
    assert_eq!(r.assignments[0].value, "after");
}
