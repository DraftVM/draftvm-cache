//! The QoS class of a thread of the cache's own work, which each such thread sets itself, since a new thread starts
//! at the default class whatever its creator's. Which class each piece of work runs at, and what a class does to a
//! thread's CPU, disk and sockets.

use std::thread::{Scope, ScopedJoinHandle};

/// `Utility` for work a build may wait on, `Background` for work nothing waits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Qos {
    Utility,
    Background,
}

// One body per platform, each with its own name; callers use `set`.
#[cfg(not(target_os = "macos"))]
pub use self::body::no_qos as set;
#[cfg(target_os = "macos")]
pub use self::body::pthread_qos as set;

/// Runs `f` on a scoped thread of `s` that first puts itself at `qos`, so the caller's thread keeps its own class.
pub(crate) fn spawn<'scope, T: Send + 'scope>(
    s: &'scope Scope<'scope, '_>,
    qos: Qos,
    f: impl FnOnce() -> T + Send + 'scope,
) -> ScopedJoinHandle<'scope, T> {
    s.spawn(move || {
        set(qos);
        f()
    })
}

mod body {
    use super::Qos;

    /// Puts the calling thread at `qos` (`pthread/qos.h`); call it as `set`.
    #[cfg(target_os = "macos")]
    pub fn pthread_qos(qos: Qos) {
        use libc::qos_class_t::{QOS_CLASS_BACKGROUND, QOS_CLASS_UTILITY};
        let class = match qos {
            Qos::Utility => QOS_CLASS_UTILITY,
            Qos::Background => QOS_CLASS_BACKGROUND,
        };
        // SAFETY: sets the calling thread's own class; no pointer is passed. Its result is not read: a failure leaves
        // the thread at its class, which changes how fast the work goes, never what it does.
        unsafe {
            libc::pthread_set_qos_class_self_np(class, 0);
        }
    }

    /// No QoS classes off macOS; call it as `set`.
    #[cfg(not(target_os = "macos"))]
    pub fn no_qos(_qos: Qos) {}
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The calling thread's class, as `pthread/qos.h` numbers it (0x15 default, 0x11 utility, 0x09 background).
    #[cfg(target_os = "macos")]
    pub fn class() -> u32 {
        let (mut c, mut p) = (libc::qos_class_t::QOS_CLASS_UNSPECIFIED, 0);
        // SAFETY: reads this thread's own class into two locals.
        unsafe { libc::pthread_get_qos_class_np(libc::pthread_self(), &mut c, &mut p) };
        c as u32
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_thread_runs_at_the_class_it_set_and_a_thread_it_makes_starts_at_the_default() {
        // pthread/qos.h: QOS_CLASS_UTILITY 0x11, QOS_CLASS_BACKGROUND 0x09, QOS_CLASS_DEFAULT 0x15
        std::thread::spawn(|| {
            set(Qos::Utility);
            assert_eq!(class(), 0x11);
            let child = std::thread::spawn(class).join().unwrap();
            assert_eq!(child, 0x15, "not inherited, so each thread sets its own");
            set(Qos::Background);
            assert_eq!(class(), 0x09);
        })
        .join()
        .unwrap();
    }

    #[test]
    fn a_spawned_thread_runs_the_work_on_a_thread_of_its_own_and_answers_it() {
        let caller = std::thread::current().id();
        let (id, n) = std::thread::scope(|s| {
            spawn(s, Qos::Background, || (std::thread::current().id(), 7))
                .join()
                .unwrap()
        });
        assert_eq!((id != caller, n), (true, 7));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_spawned_thread_runs_at_its_class_and_its_caller_keeps_its_own() {
        std::thread::spawn(|| {
            assert_eq!(class(), 0x15, "a new thread starts at the default class");
            let inside = std::thread::scope(|s| spawn(s, Qos::Utility, class).join().unwrap());
            assert_eq!((inside, class()), (0x11, 0x15));
        })
        .join()
        .unwrap();
    }
}
