//! The flags of `build --fill`, the fill's own run (`cli/fill_behind.rs`).

use super::*;

/// `build --fill`, the fill's own run, takes no device, so it never starts an app.
#[test]
fn the_fills_own_run_refuses_a_device() {
    let base = ["--project", "p", "--scheme", "S", "--fill"];
    let with = |extra: &[&str]| {
        let all: Vec<String> = base.iter().chain(extra).map(|s| s.to_string()).collect();
        parse(&all)
    };
    assert!(with(&[]).is_ok());
    let device = ["--device", "2661BE54-DC11-4F52-A9AB-1C0BC767A4AE"];
    let refused = with(&device).err().unwrap_or_default();
    assert!(
        refused.starts_with("--fill takes no --device\nusage: "),
        "{refused}"
    );
}
