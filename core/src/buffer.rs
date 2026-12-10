use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

/// Configuration for the write buffer.
pub struct WriteBufferConfig {
    /// Max pending changes per collection before auto-flush. The default, 1,
    /// writes every operation to disk immediately.
    pub max_docs: usize,
    /// Background flush interval in seconds (default 5).
    pub flush_interval_secs: u64,
}

impl Default for WriteBufferConfig {
    fn default() -> Self {
        WriteBufferConfig {
            max_docs: 1,
            flush_interval_secs: 5,
        }
    }
}

/// Tracks which collections have pending (unflushed) writes.
/// The actual documents live in the in-memory `Collection.documents` —
/// the buffer only marks which collections need to be written to disk.
pub struct WriteBuffer {
    /// collection_name → number of pending inserts since last flush.
    dirty: Mutex<HashMap<String, usize>>,
    config: Mutex<WriteBufferConfig>,
}

impl WriteBuffer {
    pub fn new(config: WriteBufferConfig) -> Self {
        WriteBuffer {
            dirty: Mutex::new(HashMap::new()),
            config: Mutex::new(config),
        }
    }

    /// Mark a collection as dirty (has pending writes).
    /// Returns `true` if the threshold is reached and the caller should flush.
    pub fn mark_dirty(&self, collection: &str, count: usize) -> bool {
        let mut dirty = self.dirty.lock().unwrap();
        let entry = dirty.entry(collection.to_string()).or_insert(0);
        *entry += count;

        let max_docs = self.config.lock().unwrap().max_docs;
        *entry >= max_docs
    }

    /// Take the set of dirty collections and reset.
    pub fn take_dirty(&self) -> HashSet<String> {
        let mut dirty = self.dirty.lock().unwrap();
        let names: HashSet<String> = dirty.keys().cloned().collect();
        dirty.clear();
        names
    }

    /// Remove a collection from the dirty set (used on drop_collection).
    pub fn remove_collection(&self, collection: &str) {
        let mut dirty = self.dirty.lock().unwrap();
        dirty.remove(collection);
    }

    pub fn has_dirty(&self) -> bool {
        !self.dirty.lock().unwrap().is_empty()
    }

    pub fn is_dirty(&self, collection: &str) -> bool {
        self.dirty.lock().unwrap().contains_key(collection)
    }

    pub fn max_docs(&self) -> usize {
        self.config.lock().unwrap().max_docs
    }

    /// Get the current flush interval in seconds.
    pub fn flush_interval_secs(&self) -> u64 {
        self.config.lock().unwrap().flush_interval_secs
    }

    /// Reconfigure buffer thresholds.
    pub fn configure(&self, max_docs: usize, flush_interval_secs: u64) {
        let mut config = self.config.lock().unwrap();
        config.max_docs = max_docs;
        config.flush_interval_secs = flush_interval_secs;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn by_default_every_change_must_be_written() {
        let buffer = WriteBuffer::new(WriteBufferConfig::default());

        assert!(buffer.mark_dirty("c", 1));
    }

    #[test]
    fn configured_threshold_is_counted_per_collection() {
        let buffer = WriteBuffer::new(WriteBufferConfig::default());
        buffer.configure(3, 60);

        assert!(!buffer.mark_dirty("a", 2));
        assert!(!buffer.mark_dirty("b", 2));
        assert!(buffer.mark_dirty("a", 1));
    }

    #[test]
    fn removed_and_taken_collections_stop_being_dirty() {
        let buffer = WriteBuffer::new(WriteBufferConfig::default());
        buffer.mark_dirty("a", 1);
        buffer.mark_dirty("b", 1);

        buffer.remove_collection("a");
        assert!(!buffer.is_dirty("a"));
        assert_eq!(buffer.take_dirty().len(), 1);
        assert!(!buffer.has_dirty());
    }
}
