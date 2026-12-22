//! For a process test that counts what a verb or a build told the service (`cas-stats`' `builds`).

/// The variable a debug build reads its record's wait from, in milliseconds (`client::record_wait`).
pub const RECORD_MS: &str = "DRAFTVM_TEST_RECORD_MS";
/// Ten minutes, which only ends a hang: the product's wait is dropped by design on a loaded Mac, and a count a test
/// holds must land.
pub const TEN_MINUTES: &str = "600000";
