//! Which files the rules take by their names: rule 5's specs, rule 10's native sources, Xcode's per-user state, and
//! what the build reads wherever it is.

use super::base;
use crate::apppack::manifest::{split, DS_STORE, PER_USER};

/// Rule 5: the extensions React Native's codegen reads a spec from.
const SPEC_EXT: [&str; 4] = [".js", ".jsx", ".ts", ".tsx"];
/// Rule 10: native source extensions; `.xcassets/` is a folder, so a file under one counts.
const NATIVE_EXT: [&str; 17] = [
    ".swift",
    ".m",
    ".mm",
    ".h",
    ".hpp",
    ".c",
    ".cpp",
    ".cc",
    ".podspec",
    ".xcconfig",
    ".entitlements",
    ".plist",
    ".storyboard",
    ".xib",
    ".modulemap",
    ".xcprivacy",
    ".pbxproj",
];

/// True when `path`, under `root`, is Xcode's per-user state or a `.DS_Store`.
pub(super) fn per_user(path: &str, root: &str) -> bool {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let (folders, name) = split(rel);
    name == DS_STORE || folders.split('/').any(|f| f == PER_USER)
}

/// Rule 5's test on a basename, React Native's own (`combine-utils.js` line 33): a prefix test, so
/// `FooNativeComponent.ios.ts`, a platform spec codegen reads, is taken.
pub(super) fn is_spec(name: &str) -> bool {
    let named = name
        .strip_prefix("Native")
        .is_some_and(|rest| !rest.is_empty())
        || name.contains("NativeComponent");
    (named && SPEC_EXT.iter().any(|e| name.ends_with(e))) || name.ends_with(".nitro.ts")
}

/// Rule 10's test: a native source extension, or a file under an `.xcassets` folder, in any case: the default APFS
/// volume folds case, and Xcode opens `S.XCCONFIG` as it opens `S.xcconfig`.
pub(in crate::apppack) fn native_ext(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    NATIVE_EXT.iter().any(|e| path.ends_with(e)) || path.contains(".xcassets/")
}

/// A file the build reads wherever it is outside a `build/` folder, git-ignored or not: a `package.json` or a spec
/// (rule 5's test) codegen reads from a dependency's root, which may be a folder git ignores, and a `firebase.json`.
pub(in crate::apppack) fn read_anywhere(path: &str) -> bool {
    let name = base(path);
    matches!(name, "package.json" | "firebase.json") || is_spec(name)
}
