//! The manifest against real checkouts: `git` makes each one in a temporary folder, with no user or system config.

use super::*;
use crate::apppack::testrepo::Repo;

/// `git hash-object` of these bytes, from git itself (`printf 'hello\n' | git hash-object --stdin`).
pub(super) const HELLO: &str = "ce013625030ba8dba906f756967f9e9ca394464a";
pub(super) const HELLO_2: &str = "c9835dfd7d3c3d547df9ed94479f556fcaf5615d"; // printf 'hello 2\n'

pub(super) fn row(path: &str, id: &str, mode: Mode) -> Row {
    Row {
        path: path.into(),
        id: id.into(),
        mode,
    }
}

fn ids(m: &Manifest) -> Vec<(&str, &str)> {
    m.rows
        .iter()
        .map(|r| (r.path.as_str(), r.id.as_str()))
        .collect()
}

#[test]
fn a_committed_file_has_the_id_git_stored_and_the_root_is_the_top_level_from_any_folder_inside() {
    let repo = Repo::new("mf-clean");
    repo.write("a/hello.txt", "hello\n");
    repo.commit();
    let m = Manifest::of_checkout(&repo.dir.join("a")).expect("a checkout");
    assert_eq!(m.rows, [row("a/hello.txt", HELLO, Mode::File)]);
    assert_eq!(m.root, repo.dir.canonicalize().expect("the folder"));
}

#[test]
fn an_edit_an_untracked_file_and_a_deletion_are_read_from_disk_and_a_commit_of_them_moves_nothing()
{
    let repo = Repo::new("mf-dirty");
    repo.write("edited.txt", "hello\n");
    repo.write("deleted.txt", "x\n");
    repo.write(".gitignore", "ignored.txt\n");
    repo.commit();
    repo.write("edited.txt", "hello 2\n");
    repo.write("new.txt", "hello\n");
    repo.write("ignored.txt", "never listed\n");
    fs::remove_file(repo.dir.join("deleted.txt")).expect("delete");
    let dirty = Manifest::of_checkout(&repo.dir).expect("a checkout");
    let ignore_id = dirty.rows[0].id.clone();
    assert_eq!(
        ids(&dirty),
        [
            (".gitignore", ignore_id.as_str()),
            ("edited.txt", HELLO_2),
            ("new.txt", HELLO)
        ]
    );
    repo.commit();
    assert_eq!(
        Manifest::of_checkout(&repo.dir).expect("a checkout").rows,
        dirty.rows
    );
}

#[test]
fn a_file_git_was_told_not_to_look_at_is_read_from_disk_all_the_same() {
    // `git update-index --assume-unchanged` and `--skip-worktree` hide an edit from `git ls-files -m` and `git status`.
    let repo = Repo::new("mf-assumed");
    for path in ["assumed.txt", "skipped.txt", "sparse.txt", "plain.txt"] {
        repo.write(path, "hello\n");
    }
    repo.commit();
    repo.git(&["update-index", "--assume-unchanged", "assumed.txt"]);
    repo.git(&[
        "update-index",
        "--skip-worktree",
        "skipped.txt",
        "sparse.txt",
    ]);
    repo.write("assumed.txt", "hello 2\n");
    repo.write("skipped.txt", "hello 2\n");
    fs::remove_file(repo.dir.join("sparse.txt")).expect("delete"); // as a sparse checkout leaves it: not on disk
    let m = Manifest::of_checkout(&repo.dir).expect("a checkout");
    assert_eq!(
        ids(&m),
        [
            ("assumed.txt", HELLO_2),
            ("plain.txt", HELLO),
            ("skipped.txt", HELLO_2)
        ]
    );
}

#[test]
fn the_exec_bit_and_a_symlink_are_modes_whether_committed_or_not() {
    let repo = Repo::new("mf-modes");
    repo.write("run.sh", "hello\n");
    repo.write("plain.txt", "hello\n");
    repo.commit();
    repo.chmod("run.sh", 0o755);
    repo.symlink("plain.txt", "link");
    let m = Manifest::of_checkout(&repo.dir).expect("a checkout");
    let link = format!("link:{:x}", Sha256::digest(b"plain.txt"));
    assert_eq!(
        m.rows,
        [
            row("link", &link, Mode::Link),
            row("plain.txt", HELLO, Mode::File),
            row("run.sh", HELLO, Mode::Exec)
        ]
    );
    repo.commit();
    let modes: Vec<Mode> = Manifest::of_checkout(&repo.dir)
        .expect("a checkout")
        .rows
        .iter()
        .map(|r| r.mode)
        .collect();
    assert_eq!(modes, [Mode::Link, Mode::File, Mode::Exec]);
}

#[test]
fn ignored_env_files_and_install_markers_are_rows_where_the_build_reads_them() {
    let repo = Repo::new("mf-extras");
    repo.write(".gitignore", ".env*\nnode_modules/\nPods/\nother/\n");
    repo.write("package.json", "{}");
    repo.write("apps/m/package.json", "{}");
    repo.write("apps/m/ios/Podfile", "pod");
    repo.write("docs/readme.md", "x");
    repo.commit();
    for path in [
        ".env",
        "apps/m/.env.production",
        "docs/.env", // no package.json beside it: not read by a build
        "node_modules/.package-lock.json",
        "node_modules/.pnpm/lock.yaml",
        "node_modules/left-pad/index.js", // the installed tree itself is never listed
        "apps/m/node_modules/.yarn-state.yml",
        "apps/m/node_modules/.yarn-integrity",
        "apps/m/ios/Pods/Manifest.lock",
        "apps/m/ios/Pods/Foo/Foo.h",
        "other/Pods/Manifest.lock", // no Podfile beside it
    ] {
        repo.write(path, "hello\n");
    }
    let m = Manifest::of_checkout(&repo.dir).expect("a checkout");
    let extra: Vec<&str> = m
        .rows
        .iter()
        .filter(|r| r.id == HELLO)
        .map(|r| r.path.as_str())
        .collect();
    assert_eq!(
        extra,
        [
            ".env",
            "apps/m/.env.production",
            "apps/m/ios/Pods/Manifest.lock",
            "apps/m/node_modules/.yarn-integrity",
            "apps/m/node_modules/.yarn-state.yml",
            "node_modules/.package-lock.json",
            "node_modules/.pnpm/lock.yaml",
        ]
    );
}

#[test]
fn a_root_env_file_is_a_row_with_no_package_json_at_the_root() {
    let repo = Repo::new("mf-rootenv");
    repo.write(".gitignore", ".env\n");
    repo.commit();
    repo.write(".env", "hello\n");
    let m = Manifest::of_checkout(&repo.dir).expect("a checkout");
    assert_eq!(m.rows.iter().filter(|r| r.path == ".env").count(), 1);
}

#[test]
fn a_folder_that_is_no_git_checkout_is_refused() {
    let dir = crate::tests::temp("mf-nogit");
    fs::create_dir_all(&dir).expect("the folder");
    let e = Manifest::of_checkout(&dir).expect_err("no checkout");
    assert!(e.starts_with("git rev-parse: "), "{e}");
}

#[test]
fn an_untracked_repository_inside_the_checkout_is_refused_since_git_lists_none_of_its_files() {
    let repo = Repo::new("mf-nested");
    repo.write("a.txt", "x");
    repo.commit();
    let inner = Repo::at(repo.dir.join("vendor/lib"));
    inner.write("Lib.m", "m");
    inner.commit();
    let e = Manifest::of_checkout(&repo.dir).expect_err("a nested repository");
    assert_eq!(
        e,
        "vendor/lib/ is a repository git does not track: its files are not listed"
    );
}

#[test]
fn a_path_with_a_line_break_is_refused_rather_than_hashed_as_two() {
    let repo = Repo::new("mf-newline");
    repo.write("a\nb.txt", "x");
    let e = Manifest::of_checkout(&repo.dir).expect_err("a line break");
    assert_eq!(e, "a path the manifest cannot hold: \"a\\nb.txt\"");
}

#[test]
fn an_initialised_submodule_gives_its_files_edits_included_and_one_never_initialised_its_commit_alone(
) {
    let lib = Repo::new("mf-sub-lib");
    lib.write("Lib.m", "hello\n");
    lib.commit();
    let app = Repo::new("mf-sub-app");
    app.write("a.txt", "x");
    app.commit();
    app.submodule(&lib, "lib");
    app.commit();
    let clean = Manifest::of_checkout(&app.dir).expect("a checkout");
    let paths: Vec<&str> = clean.rows.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(paths, [".gitmodules", "a.txt", "lib", "lib/Lib.m"]);
    assert_eq!(
        (clean.rows[2].mode, clean.rows[3].id.as_str()),
        (Mode::Gitlink, HELLO)
    );
    // An edit inside the submodule moves no entry of the outer index: only the walk into it sees it.
    app.write("lib/Lib.m", "hello 2\n");
    let dirty = Manifest::of_checkout(&app.dir).expect("a checkout");
    assert_eq!(dirty.rows[3], row("lib/Lib.m", HELLO_2, Mode::File));
    assert_eq!(dirty.rows[2], clean.rows[2]);
    // The submodule moved to another commit and not staged: the row is the commit it is at, not the staged one.
    let sub = Repo {
        dir: app.dir.join("lib"),
    };
    sub.git(&["checkout", "-q", "--", "Lib.m"]);
    sub.git(&["commit", "-q", "--allow-empty", "-m", "moved"]);
    let moved = Manifest::of_checkout(&app.dir).expect("a checkout");
    let head = sub.git(&["rev-parse", "HEAD"]);
    assert_eq!(
        (moved.rows[2].id.as_str(), moved.rows[2].mode),
        (head.trim(), Mode::Gitlink)
    );
    assert_ne!(moved.rows[2], clean.rows[2]);
    assert_eq!(moved.rows[3], clean.rows[3]);
    // A fresh clone without --recurse-submodules: the folder is empty, the commit is the row.
    let bare = crate::tests::temp("mf-sub-clone");
    app.git(&["clone", "-q", ".", bare.to_str().expect("utf-8")]);
    let cloned = Manifest::of_checkout(&bare).expect("a checkout");
    let paths: Vec<&str> = cloned.rows.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(paths, [".gitmodules", "a.txt", "lib"]);
    assert_eq!(cloned.rows[2], clean.rows[2]);
    // Files in its folder and no `.git`: git lists nothing in there, so nothing would key them (the spec review).
    fs::write(bare.join("lib/Config.xcconfig"), "A=1").expect("the file");
    assert_eq!(
        Manifest::of_checkout(&bare).map(|m| m.rows.len()),
        Err("lib: a submodule's folder that holds files and no .git".to_string())
    );
}

#[test]
fn a_git_environment_pointing_elsewhere_does_not_redirect_the_manifest() {
    // `git()` drops GIT_DIR and its two siblings; the variables are process-wide, so this test only pins the list.
    let c = git(Path::new("/x"));
    let dropped: Vec<_> = c
        .get_envs()
        .filter(|(_, v)| v.is_none())
        .map(|(k, _)| k.to_owned())
        .collect();
    assert_eq!(dropped, ["GIT_DIR", "GIT_INDEX_FILE", "GIT_WORK_TREE"]);
    let set: Vec<_> = c
        .get_envs()
        .filter_map(|(k, v)| v.map(|v| (k.to_owned(), v.to_owned())))
        .collect();
    assert_eq!(set, [("GIT_OPTIONAL_LOCKS".into(), "0".into())]);
}

#[test]
fn git_is_run_without_the_checkout_s_fsmonitor() {
    // The run's group kill would take a fsmonitor daemon with it on every lookup, and a hook is a process more.
    let repo = Repo::new("mf-fsmonitor");
    repo.write("a.txt", "hello\n");
    repo.commit();
    let (hook, ran) = (
        repo.dir.join(".git/fsmonitor.sh"),
        repo.dir.join(".git/ran"),
    );
    // Written as every test's program is: a hook git could not run for "Text file busy" would pass this test too.
    crate::tests::script(&hook, &format!("#!/bin/sh\ntouch '{}'\n", ran.display()));
    repo.git(&["config", "core.fsmonitor", hook.to_str().expect("utf-8")]);
    repo.write("a.txt", "hello 2\n");
    let manifest = Manifest::of_checkout(&repo.dir).expect("a checkout");
    assert_eq!(ids(&manifest), [("a.txt", HELLO_2)]);
    assert!(!ran.exists(), "the fsmonitor hook ran");
    // The argument itself, since a hook is only one kind of fsmonitor: `true` would start git's own daemon.
    let git = git(&repo.dir);
    let args: Vec<_> = git.get_args().take(2).collect();
    assert_eq!(args, ["-c", "core.fsmonitor=false"]);
}

#[test]
fn only_the_shim_on_macos_is_traded_for_the_git_xcrun_names_and_the_name_alone_stands_for_none() {
    let xcode = || Some(PathBuf::from("/Xcode/usr/bin/git"));
    let (shim, brew) = (
        Some(PathBuf::from(SHIM)),
        Some(PathBuf::from("/opt/homebrew/bin/git")),
    );
    assert_eq!(
        chosen(shim.clone(), true, xcode),
        Path::new("/Xcode/usr/bin/git")
    );
    assert_eq!(chosen(shim.clone(), false, xcode), Path::new(SHIM));
    assert_eq!(
        chosen(brew, true, xcode),
        Path::new("/opt/homebrew/bin/git")
    );
    assert_eq!(chosen(shim, true, || None), Path::new(NAME));
    assert_eq!(chosen(None, true, xcode), Path::new(NAME));
}

#[test]
fn the_file_a_command_prints_is_taken_only_when_it_exits_0_and_the_file_is_there() {
    let sh = |script: &str| {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", script]);
        c
    };
    let printed = printed_file(&mut sh("echo /bin/sh"));
    assert_eq!(printed.as_deref(), Some(Path::new("/bin/sh")));
    assert_eq!(printed_file(&mut sh("echo /no/such/git")), None);
    assert_eq!(printed_file(&mut sh("echo /bin/sh; exit 3")), None);
}

#[cfg(target_os = "macos")]
#[test]
fn the_git_that_is_run_is_the_real_one_and_never_the_shim_that_asks_xcrun_on_every_start() {
    // `/usr/bin/git` on macOS finds the real git through `xcrun` each time it starts: a tenth of a second on a
    // quiet Mac, and over the 30 s deadline while other processes start. The real one is found once a process.
    let git = program();
    assert!(git.is_absolute() && git.is_file(), "{}", git.display());
    assert_ne!(git, Path::new("/usr/bin/git"));
    assert_eq!(
        program().as_os_str(),
        super::git(Path::new("/")).get_program()
    );
}
