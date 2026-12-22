//! The two names a build's settings are filed under, `<app>/<env digest>`, each one safe path segment.

/// `<app>/<env digest>`; None unless each is one `segment` and the app is not led by `_`.
pub(crate) fn ns_dir(app: &str, env_digest: &str) -> Option<String> {
    (app_ok(app) && segment(env_digest)).then(|| format!("{app}/{env_digest}"))
}

/// True when `app` can name a folder: one `segment`, not led by `_`.
pub(crate) fn app_ok(app: &str) -> bool {
    segment(app) && !app.starts_with('_')
}

/// One path segment, so no name climbs out of its folder.
fn segment(p: &str) -> bool {
    (1..=128).contains(&p.len())
        && p.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
        && p != "."
        && p != ".."
}
