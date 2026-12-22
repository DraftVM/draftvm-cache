use crate::rpc::kv::Value;
use crate::store::{namespace, Id};
use base64::Engine;
use prost::Message;

/// A Gradle key in the store: this prefix, then the key as Gradle sends it, so no key of Xcode's plugin (a binary
/// digest) is ever read as Gradle's, nor the reverse.
pub(crate) const KEY_PREFIX: &str = "gradle/";
/// The longest key taken: Gradle's are 32 lowercase hex digits (a 128-bit `HashCode`), and 64 leaves a 256-bit one
/// room. With the prefix it stays within the store's 127-byte key.
const MAX_KEY_DIGITS: usize = 64;
/// The one entry of an artifact's value: the 32-byte id of the blob holding the artifact's bytes, under a versioned
/// name, so a later layout is a name an older reader does not find and answers a miss.
const ENTRY: &str = "gradle.v1";
/// The user name of the credential: Gradle sends `credentials { username; password }` as HTTP Basic.
pub(crate) const USER: &str = "draftvm";

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub key: Vec<u8>,
}

/// The path every Gradle URL starts with; the service's start line names it.
pub(crate) const PREFIX: &str = "/cache/";

/// The target of `path`: `/cache/<app>/<env digest>/<key>`, the key 1 to `MAX_KEY_DIGITS` lowercase hex digits and
/// the namespace two segments `namespace::ns_dir` takes, so no part can climb out of a folder; anything else is refused
/// with why. Gradle appends the key to the URL it is given, so the namespace is the URL's path.
pub(crate) fn target(path: &str) -> Result<Target, &'static str> {
    const FORM: &str = "a path is /cache/<app>/<env digest>/<key>";
    let rest = path.strip_prefix(PREFIX).ok_or(FORM)?;
    let [app, digest, key] = rest.split('/').collect::<Vec<_>>()[..] else {
        return Err(FORM);
    };
    namespace::ns_dir(app, digest).ok_or(
        "a namespace is <app>/<env digest>, each 1 to 128 of A-Z a-z 0-9 . _ - and the app not led by _",
    )?;
    let hex = key
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if key.is_empty() || key.len() > MAX_KEY_DIGITS || !hex {
        return Err("a key is 1 to 64 lowercase hex digits");
    }
    Ok(Target {
        key: [KEY_PREFIX, key].concat().into_bytes(),
    })
}

pub(crate) fn value(id: &Id) -> Vec<u8> {
    Value {
        entries: [(ENTRY.to_string(), id.to_vec())].into(),
    }
    .encode_to_vec()
}

pub(crate) fn artifact(value: &[u8]) -> Option<Id> {
    let v = Value::decode(value).ok()?;
    if v.entries.len() != 1 {
        return None;
    }
    Id::try_from(v.entries.get(ENTRY)?.as_slice()).ok()
}

pub(crate) fn credential(secret: &[u8]) -> Vec<u8> {
    let pair = [USER.as_bytes(), b":", secret].concat();
    let encoded = base64::engine::general_purpose::STANDARD.encode(pair);
    [b"Basic ".as_slice(), encoded.as_bytes()].concat()
}

pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{named, whole};
    use std::collections::BTreeSet;

    #[test]
    fn a_path_names_a_namespace_and_a_key() {
        let k = "0123456789abcdef0123456789abcdef";
        assert_eq!(
            target(&format!("/cache/app-1/d.2_x/{k}")),
            Ok(Target {
                key: format!("gradle/{k}").into_bytes(),
            })
        );
        assert!(target(&format!("/cache/a/d/{}", "f".repeat(64))).is_ok());
    }

    #[test]
    fn every_other_path_is_refused() {
        let k = "0123456789abcdef";
        for bad in [
            "/cache/".to_string(),
            "/cache/a/d/".to_string(),
            format!("/{k}"),
            format!("/cachex/{k}"),
            format!("/cache/{k}"),
            format!("/cache/a/d/{}", k.to_uppercase().replace('0', "A")),
            format!("/cache/a/d/{k}g"),
            format!("/cache/a/d/{}", "a".repeat(65)),
            format!("/cache/../{k}"),
            format!("/cache/app/../{k}"),
            format!("/cache/app/./{k}"),
            format!("/cache/_unknown/_/{k}"),
            format!("/cache/app/{k}"),
            format!("/cache/a/b/c/{k}"),
            format!("/cache/app/d/{k}/"),
            format!("/cache/app//{k}"),
            format!("/cache/%2e%2e/d/{k}"),
            format!("/cache/{}/d/{k}", "a".repeat(129)),
            format!("/cache/a/d/{k}%00"),
        ] {
            assert!(target(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_artifacts_value_is_a_store_value_naming_its_blob() {
        let id: Id = [7; 32];
        let v = value(&id);
        assert!(whole(&v), "the store reads it as whole");
        assert_eq!(named(&v), BTreeSet::from([id]), "it names its blob");
        assert_eq!(artifact(&v), Some(id));
        let mut golden = vec![10, 45, 10, 9];
        golden.extend_from_slice(b"gradle.v1");
        golden.extend_from_slice(&[18, 32]);
        golden.extend_from_slice(&[7; 32]);
        assert_eq!(
            v, golden,
            "the layout every store and pack on every host holds: a rename misses them all"
        );
    }

    #[test]
    fn a_value_it_did_not_write_names_no_artifact() {
        let two = Value {
            entries: [(ENTRY.into(), vec![1; 32]), ("x".into(), vec![2; 32])].into(),
        };
        let other = Value {
            entries: [("value".into(), vec![1; 32])].into(),
        };
        let short = Value {
            entries: [(ENTRY.into(), vec![1; 31])].into(),
        };
        for v in [two, other, short] {
            assert_eq!(artifact(&v.encode_to_vec()), None, "{v:?}");
        }
        assert_eq!(artifact(b"\x0a\xff"), None, "bytes that are no Value");
    }

    #[test]
    fn the_credential_is_http_basic_of_the_user_and_the_secret() {
        assert_eq!(credential(b"s3cret"), b"Basic ZHJhZnR2bTpzM2NyZXQ=");
    }

    #[test]
    fn constant_time_eq_compares_every_byte_and_the_length() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"xbc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
        assert!(constant_time_eq(b"", b""));
    }
}
