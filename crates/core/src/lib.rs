//! The build cache: a compilation-cache service for Xcode, a build cache for Gradle, the store under both, and the
//! `build` command that runs xcodebuild with the cache on and reuses a finished app when no native input changed.

#![cfg_attr(not(test), warn(unreachable_pub))]

pub mod apppack;
pub mod build;
mod buildcache;
mod cf;
pub mod cli;
pub mod client;
pub(crate) mod fs_at;
mod one_spawn;
pub mod proc;
pub mod qos;
pub mod rpc;
pub mod service;
pub mod store;
pub(crate) mod wire;

#[cfg(test)]
mod tests;

use std::sync::{Mutex, MutexGuard};

/// The service's counts, its log file, the store's index and its fault stay usable after a panic elsewhere: each
/// holds whole values only, so a poisoned lock is taken as it is.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
