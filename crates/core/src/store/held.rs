//! What the store holds now, for the service's `Stats` and its status line.

use super::Store;
use crate::lock;

/// What the store holds now, for the service's `Stats`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Held {
    pub blobs: u64,
    pub blob_bytes: u64,
    pub keys: u64,
}

impl Store {
    /// What the store holds now.
    pub(crate) fn held(&self) -> Held {
        let st = lock(&self.state);
        let index = &st.index;
        Held {
            blobs: index.blobs.len() as u64,
            blob_bytes: index.blobs.values().sum(),
            keys: index.keys.len() as u64,
        }
    }
}
