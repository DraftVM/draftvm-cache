//! The blobs a value names. A value is the plugin's own protobuf, opaque to us but for one fact the Xcode note found:
//! it holds pairs of the plugin's 65-byte local id and the 32-byte id `Save` answered. So the ids a value names are
//! its 32-byte length-delimited fields at any depth, which a protobuf wire walk finds without the schema.

use super::Id;
use std::collections::BTreeSet;

/// How deep the walk follows nested messages: the plugin's ids sit at depth 4 (`Value`, its map entry, the plugin's
/// message, a pair); a bound keeps a hostile value from recursing without end.
const MAX_DEPTH: u32 = 8;

/// The ids `value` names: every 32-byte length-delimited field of its protobuf, at any depth up to `MAX_DEPTH`. A field
/// that does not parse as a whole message is a leaf, so a string or a 65-byte local id adds nothing.
pub fn named(value: &[u8]) -> BTreeSet<Id> {
    let mut ids = BTreeSet::new();
    walk(value, 0, &mut ids);
    ids
}

/// Adds the ids of `b` to `ids` and answers true when `b` is a whole message; a part that does not parse adds nothing.
fn walk(b: &[u8], depth: u32, ids: &mut BTreeSet<Id>) -> bool {
    let mut found = BTreeSet::new();
    let mut i = 0;
    while i < b.len() {
        let Some((key, n)) = varint(&b[i..]) else {
            return false;
        };
        i += n;
        if key >> 3 == 0 {
            return false; // field number 0 is not a field
        }
        let skip = match key & 7 {
            0 => varint(&b[i..]).map(|(_, n)| n),
            1 => Some(8),
            5 => Some(4),
            2 => {
                let Some((len, n)) = varint(&b[i..]) else {
                    return false;
                };
                let field = usize::try_from(len)
                    .ok()
                    .and_then(|len| b.get(i + n..(i + n).checked_add(len)?));
                let Some(field) = field else {
                    return false;
                };
                match Id::try_from(field) {
                    Ok(id) => {
                        found.insert(id);
                    }
                    Err(_) if depth < MAX_DEPTH => {
                        walk(field, depth + 1, &mut found);
                    }
                    Err(_) => {}
                }
                Some(n + field.len())
            }
            _ => None, // groups (3, 4) are deprecated and unused by the plugin; 6 and 7 do not exist
        };
        let Some(skip) = skip else {
            return false;
        };
        i += skip;
    }
    if i != b.len() {
        return false;
    }
    ids.extend(found);
    true
}

/// A base-128 varint at the start of `b`, and its length; None when cut or longer than ten bytes.
fn varint(b: &[u8]) -> Option<(u64, usize)> {
    let mut v = 0u64;
    for (i, &x) in b.iter().take(10).enumerate() {
        v |= u64::from(x & 0x7f) << (7 * i);
        if x < 0x80 {
            return Some((v, i + 1));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A protobuf field by hand, independent of prost: tag, then a length for wire type 2.
    fn field(num: u8, wire: u8, body: &[u8]) -> Vec<u8> {
        let mut v = vec![(num << 3) | wire];
        if wire == 2 {
            assert!(body.len() < 128);
            v.push(body.len() as u8);
        }
        v.extend_from_slice(body);
        v
    }

    /// A value shaped as the plugin's: `Value{entries{"value": {1: header, 2: {2: {1: local, 2: remote}}..., 2: name}}}`.
    fn plugin_value(remotes: &[[u8; 32]]) -> Vec<u8> {
        let mut inner = field(1, 2, &field(1, 2, &[2, 0]));
        for r in remotes {
            let pair = [field(1, 2, &[0xab; 65]), field(2, 2, r)].concat();
            inner.extend(field(2, 2, &field(2, 2, &pair)));
        }
        inner.extend(field(2, 2, b"llvm::cas::schema::compile_job_result::v1"));
        let entry = [field(1, 2, b"value"), {
            let mut f = vec![
                0x12,
                0x80 | (inner.len() as u8 & 0x7f),
                (inner.len() >> 7) as u8,
            ];
            f.extend(&inner);
            f
        }]
        .concat();
        let mut v = vec![0x0a];
        let n = entry.len();
        v.extend([0x80 | (n as u8 & 0x7f), (n >> 7) as u8]);
        v.extend(entry);
        v
    }

    #[test]
    fn the_plugins_remote_ids_are_found_and_nothing_else() {
        let (a, b) = ([1; 32], [2; 32]);
        assert_eq!(named(&plugin_value(&[a, b])), BTreeSet::from([a, b]));
        assert_eq!(named(&plugin_value(&[])), BTreeSet::new());
    }

    #[test]
    fn the_other_wire_types_are_skipped_whole() {
        let id = [7; 32];
        let v = [
            field(1, 0, &[0x96, 0x01]), // a two-byte varint
            field(2, 1, &[9; 8]),       // fixed64
            field(3, 5, &[9; 4]),       // fixed32
            field(4, 2, &id),
        ]
        .concat();
        assert_eq!(named(&v), BTreeSet::from([id]));
        // fixed64 one byte short: the message is cut, nothing is named
        let cut = [field(4, 2, &id), field(2, 1, &[9; 7])].concat();
        assert_eq!(named(&cut), BTreeSet::new());
    }

    #[test]
    fn bytes_that_are_not_a_message_name_nothing() {
        for bad in [
            &[0x0a, 0x20][..], // a length past the end
            &[0x03],           // a group
            &[0x07],           // wire type 7
            &[0x02, 0x00],     // field 0
            &[0x08, 0xff],     // a varint cut
            &[0x08; 1][..],    // a tag without its value
        ] {
            assert_eq!(named(bad), BTreeSet::new(), "{bad:?}");
        }
        // field number 0 is no field, even with an id's length behind it
        let zero = [&[0x02, 32][..], &[4; 32]].concat();
        assert_eq!(named(&zero), BTreeSet::new());
        // an id inside a part that does not parse is not named, but its parsed siblings are
        let id = [5; 32];
        let v = [field(1, 2, &id), field(2, 2, &[0x0a, 0x40, 1, 2])].concat();
        assert_eq!(named(&v), BTreeSet::from([id]));
    }

    #[test]
    fn a_ten_byte_varint_is_read_and_an_eleventh_byte_refused() {
        assert_eq!(
            varint(&[0xff; 9].iter().copied().chain([0x01]).collect::<Vec<_>>()),
            Some((u64::MAX, 10))
        );
        assert_eq!(varint(&[0x80; 11]), None);
        assert_eq!(varint(&[0x96, 0x01]), Some((150, 2)));
    }

    #[test]
    fn the_walk_stops_at_its_depth() {
        let id = [3; 32];
        let mut v = field(1, 2, &id);
        for _ in 0..MAX_DEPTH {
            v = field(1, 2, &v);
        }
        assert_eq!(named(&v), BTreeSet::from([id]), "at the bound");
        let deeper = field(1, 2, &v);
        assert_eq!(named(&deeper), BTreeSet::new(), "one past it");
    }
}
