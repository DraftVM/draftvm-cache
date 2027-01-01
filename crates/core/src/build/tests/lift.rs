//! The guard that lifts what a test planted (modes, flags, ACLs, FIFOs) under its scratch folder and deletes it, and
//! the helpers that plant them.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// `cut::LIFT_ACLS`, copied so a mutant planted in it by hand leaves the guard whole.
const LIFT: &[&str] = &[
    "(",
    "-type",
    "d",
    "-acl",
    "-exec",
    "/bin/chmod",
    "-N",
    "{}",
    ";",
    ")",
    "-o",
    "(",
    "-type",
    "l",
    "-exec",
    "/bin/chmod",
    "-h",
    "-N",
    "{}",
    "+",
    ")",
    "-o",
    "-exec",
    "/bin/chmod",
    "-N",
    "{}",
    "+",
];

/// The flags lifted, before the ACLs and again after them, as `unlock` does.
const FLAGS: (&str, &[&str], &[&str]) = ("/usr/bin/chflags", &["-R", "-P", "nouchg,nouappnd"], &[]);

/// Lifts what a test planted under its scratch folder and deletes it, also when the test fails: a planted deny would
/// keep the folder from every later delete. Steps of its own, each bounded (its `chmod -R -N` after the FIFOs and links go), so a
/// mutant of `unlock`'s leaves them whole.
pub(super) struct Lift(pub(super) PathBuf);

impl Drop for Lift {
    fn drop(&mut self) {
        let mut steps: Vec<(&str, &[&str], &[&str])> = vec![("/bin/chmod", &["-R", "u+rwx"], &[])];
        if cfg!(target_os = "macos") {
            steps.extend([
                FLAGS,
                ("/usr/bin/find", &["-P"], LIFT),
                FLAGS,
                (
                    "/usr/bin/find",
                    &["-P"],
                    &["(", "-type", "p", "-o", "-type", "l", ")", "-delete"],
                ),
                ("/bin/chmod", &["-R", "-P", "-N"], &[]),
                ("/bin/chmod", &["-R", "u+rwx"], &[]),
            ]);
        }
        // A pass clears one more level of what a test made to survive one unlock (`what_stays_says_what_unlock_refused`'s
        // tree goes in two, measured), so a test that failed with its tree whole leaves nothing.
        for _ in 0..3 {
            for (tool, before, after) in &steps {
                let mut cmd = Command::new(tool);
                cmd.args(*before).arg(&self.0).args(*after);
                let _ran =
                    crate::proc::run(tool, &mut cmd, b"", std::time::Duration::from_secs(10), 0);
            }
            if fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                break;
            }
        }
    }
}

pub(super) fn plant(at: &Path, deny: &str) {
    let mut plant = Command::new("/bin/chmod");
    plant.args(["+a", deny]).arg(at);
    assert!(
        crate::one_spawn::status(&mut plant).unwrap().success(),
        "{}",
        at.display()
    );
}

pub(super) fn flag(at: &Path, flags: &str) {
    let mut flag = Command::new("/usr/bin/chflags");
    flag.arg(flags).arg(at);
    assert!(
        crate::one_spawn::status(&mut flag).unwrap().success(),
        "{}",
        at.display()
    );
}

/// `at`'s own ACL, as `ls -led` prints it.
pub(super) fn acl_of(at: &Path) -> String {
    let mut ls = Command::new("/bin/ls");
    ls.arg("-led").arg(at);
    String::from_utf8(crate::one_spawn::output(&mut ls).unwrap().stdout).unwrap()
}
