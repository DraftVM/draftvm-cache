//! A process holding kernel locks for a test: a fill or a build somewhere else, as a lock's holder looks.

use std::fs;
use std::path::PathBuf;

/// A `sleep 1000` that alone holds the kernel lock of each file at `paths` (made if missing): each is locked here,
/// its descriptor handed to the child (close-on-exec cleared there, as `Flight::pass_to` hands a lock) and closed
/// here, so the lock lasts until the child ends. The files are opened and the child spawned under `one_spawn`'s lock,
/// so no child another test forks meanwhile holds the lock past this one. Its sleep outlives every bound of the tests
/// (rule 16): a test that waits for it to end fails at its bound unless something stops it, and a test that fails
/// first still ends it, as the guard drops; it has no stdout or stderr, so a child that outlived its test holds no
/// test runner's pipe open.
pub fn holding(paths: &[PathBuf]) -> Holding {
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;
    let mut sleep = std::process::Command::new("sleep");
    sleep
        .arg("1000")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let child = crate::one_spawn::spawn_with(sleep, |cmd| {
        let files: Vec<fs::File> = paths
            .iter()
            .map(|path| {
                let file = fs::OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(path)?;
                file.try_lock()?;
                Ok(file)
            })
            .collect::<std::io::Result<_>>()?;
        let fds: Vec<i32> = files.iter().map(AsRawFd::as_raw_fd).collect();
        // SAFETY: the closure runs in the child between fork and exec; fcntl(2) is async-signal-safe, and it reads the
        // vector without allocating.
        unsafe {
            cmd.pre_exec(move || {
                for fd in &fds {
                    if libc::fcntl(*fd, libc::F_SETFD, 0) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
        Ok(files)
    })
    .unwrap();
    Holding(child)
}

/// `holding`'s child, killed and reaped when it drops, a test's panic included.
pub struct Holding(std::process::Child);

impl std::ops::Deref for Holding {
    type Target = std::process::Child;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Holding {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Drop for Holding {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
