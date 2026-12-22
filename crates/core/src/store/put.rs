//! A value put under its key: landed if the key is new, or its value torn, gone or naming a blob the store does not
//! hold, and refused when it names a blob the store does not hold, so no value is left
//! naming a deleted blob (`evict`).
//!
//! A held value whose blobs are not all held is replaced as a torn one is, for an Xcode build's store and Gradle's
//! alike: no GetValue serves it (`holds_all`), so its key misses until a put of the same bytes finds the blobs back,
//! which for Gradle never comes, since an entry is never the same bytes twice, and for Xcode not when its output
//! differs between two compiles. The replacement is decided under `replacing` with the held value read again, so a
//! value whose blobs a Save brought back before that read stays; a Save that lands them after it, as a new file and
//! so without `replacing`, loses that value to the put's, whose blobs are held too, and the blobs it brought stay for
//! the reaper. Either value is the key's output, and none is served without its blobs. An eviction that took the
//! blobs out of the index drops only a value that still names them (`drop_naming`), so the put's stays.

use super::{
    hex, lock, named, pause, read_if_present, remove_if_present, whole, Id, Put, Store, KEYS,
    MAX_KEY,
};
use std::collections::BTreeSet;
use std::io;

impl Store {
    /// Stores a value under its key if the key is new. A second, different value is dropped while the held one is whole
    /// and its blobs held, and replaces it otherwise; a new one naming a blob not held is refused.
    pub(crate) fn put_value(&self, key: &[u8], value: &[u8]) -> io::Result<Put> {
        if key.is_empty() || key.len() > MAX_KEY {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("a key is 1 to {MAX_KEY} bytes, not {}", key.len()),
            ));
        }
        let name = hex(key);
        let ids = named(value);
        // Twice at most: blobs a Save brought back as a new file, outside `replacing`, after the refusal checked them
        // again under it, make the put land its value once more rather than lose it.
        for again in [false, true] {
            let put = self.land_value(key, value, &name)?;
            // Checked once the value is in place and indexed: an eviction takes its blobs out of the index before it
            // scans the keys (`evict`), so a value landed while they were held is one its scan reads, and one checked
            // after is refused here. A value held already (`Same`) stays whatever its blobs.
            if put != Put::New || self.holds_all(&ids) {
                return Ok(put);
            }
            if self.refuse_unless_held(key, value, &name, &ids)? {
                return Ok(Put::New);
            }
            if again || !self.holds_all(&ids) {
                break;
            }
        }
        Ok(Put::Refused)
    }

    /// Deletes a put's value, which named a blob not held; false, and nothing deleted, when its
    /// blobs are all held again, checked under `replacing`, which a Save holds while it indexes a file it found, so a
    /// value a second put of the same bytes may have been told is stored stays. A put replacing a value that does not
    /// stay (`stays`) holds `replacing` too, so the file is still these bytes, gone, or a value such a put landed over
    /// them, which stays.
    fn refuse_unless_held(
        &self,
        key: &[u8],
        value: &[u8],
        name: &str,
        ids: &BTreeSet<Id>,
    ) -> io::Result<bool> {
        let path = self.dir.join(KEYS).join(name);
        self.pauses.at(pause::PUT_UNHELD);
        let _replacing = lock(&self.replacing);
        if self.holds_all(ids) {
            return Ok(true);
        }
        self.pauses.at(pause::PUT_REFUSING);
        if read_if_present(&path)?.is_none_or(|v| v == value) {
            self.drop_key(key, &path)?;
        }
        Ok(false)
    }

    /// True when the index holds every one of `ids`, the blobs a value names: a put keeps it, a GetValue serves it.
    pub(super) fn holds_all(&self, ids: &BTreeSet<Id>) -> bool {
        let st = lock(&self.state);
        ids.iter().all(|id| st.index.blobs.contains_key(id))
    }

    /// True when `held`, the value a key holds, stays against a put of `value`: the same bytes, or another whole value
    /// whose blobs are all held (first writer wins). A torn or gone value, or one naming a blob not held, is replaced.
    fn stays(&self, held: Option<&[u8]>, value: &[u8]) -> bool {
        held.is_some_and(|h| h == value || (whole(h) && self.holds_all(&named(h))))
    }

    /// `put` up to its check of the blobs: lands the value if the key is new, or over one that does not stay.
    fn land_value(&self, key: &[u8], value: &[u8], name: &str) -> io::Result<Put> {
        let path = self.dir.join(KEYS).join(name);
        if !lock(&self.state).index.keys.contains(key) {
            self.pauses.at(pause::PUT_NEW);
            let landed = self.land(&path, value)?;
            lock(&self.state).index.keys.insert(key.to_vec());
            if landed {
                return Ok(Put::New);
            }
        }
        // Held, or landed by a concurrent put between the lookup and the link: compare with what won.
        let mut held = read_if_present(&path)?;
        self.pauses.at(pause::PUT_HELD);
        if !self.stays(held.as_deref(), value) {
            // A value torn by a power loss, which `open` no longer reads, gone while its key is held, or naming a
            // blob not held (its file deleted by hand or not restored, or found bad, or evicted): this put replaces
            // it, as the start once deleted a torn one first, under `replacing` and only while it still does not
            // stay: a whole value another put landed meanwhile, or one whose blobs a Save brought back, is never
            // overwritten.
            self.pauses.at(pause::PUT_REPLACING);
            let _replacing = lock(&self.replacing);
            held = read_if_present(&path)?;
            if !self.stays(held.as_deref(), value) {
                self.pauses.at(pause::PUT_REPLACE_LOCKED);
                remove_if_present(&path)?;
                self.pauses.at(pause::PUT_REPLACED);
                if self.land(&path, value)? {
                    lock(&self.state).index.keys.insert(key.to_vec());
                    return Ok(Put::New);
                }
                held = read_if_present(&path)?;
            }
        }
        Ok(match held {
            Some(held) if held == value => Put::Same,
            _ => Put::Dropped,
        })
    }
}
