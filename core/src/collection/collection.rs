use std::collections::HashMap;

use serde_json::Value;

use crate::error::{DbError, DbResult};
use crate::index::hash_index::HashIndex;
use crate::index::range_index::RangeIndex;
use crate::index::unique_index::UniqueIndex;
use crate::storage::definition::{CollectionDefinition, IndexDefinition, IndexKind};
use crate::validation::schema::Schema;

/// Wrapper that allows collections to be lazily loaded from disk.
pub enum LazyCollection {
    /// Collection exists on disk but has not been loaded yet.
    Unloaded,
    /// Collection is fully loaded in memory.
    Loaded(Collection),
}

impl LazyCollection {
    /// Get a reference to the loaded collection, or `None` if unloaded.
    pub fn as_loaded(&self) -> Option<&Collection> {
        match self {
            LazyCollection::Loaded(col) => Some(col),
            LazyCollection::Unloaded => None,
        }
    }

    /// Get a mutable reference to the loaded collection, or `None` if unloaded.
    pub fn as_loaded_mut(&mut self) -> Option<&mut Collection> {
        match self {
            LazyCollection::Loaded(col) => Some(col),
            LazyCollection::Unloaded => None,
        }
    }
}

/// Raw contents of the files a collection was loaded from (or last written to),
/// used to detect changes made by other processes.
#[derive(Debug, Default)]
pub struct Stamp {
    pub data: Vec<u8>,
    pub definition: Vec<u8>,
}

/// Represents an in-memory collection of JSON documents.
#[derive(Debug)]
pub struct Collection {
    pub name: String,
    pub documents: Vec<Value>,
    pub hash_indexes: HashMap<String, HashIndex>,
    pub unique_indexes: HashMap<String, UniqueIndex>,
    pub range_indexes: HashMap<String, RangeIndex>,
    pub schema: Option<Schema>,
    pub stamp: Stamp,
}

impl Collection {
    pub fn new(name: &str) -> Self {
        Collection {
            name: name.to_string(),
            documents: Vec::new(),
            hash_indexes: HashMap::new(),
            unique_indexes: HashMap::new(),
            range_indexes: HashMap::new(),
            schema: None,
            stamp: Stamp::default(),
        }
    }

    /// Load documents into this collection (from storage).
    pub fn load(&mut self, docs: Vec<Value>) {
        self.documents = docs;
    }

    /// Insert a document. Validates against schema and indexes.
    /// Returns the position of the inserted document.
    pub fn insert(&mut self, doc: Value) -> DbResult<usize> {
        // Validate schema
        if let Some(ref schema) = self.schema {
            schema.validate(&doc)?;
        }

        let pos = self.documents.len();

        // Check unique indexes
        for (_, idx) in &self.unique_indexes {
            if let Some(val) = doc.get(&idx.field) {
                idx.check_unique(val)?;
            }
        }

        self.documents.push(doc.clone());

        // Update indexes
        self.update_indexes_for_insert(pos, &doc);

        Ok(pos)
    }

    /// Insert several documents: either all of them or, on error, none.
    pub fn insert_all(&mut self, docs: &[Value]) -> DbResult<()> {
        let previous_len = self.documents.len();
        for doc in docs {
            if let Err(e) = self.insert(doc.clone()) {
                self.documents.truncate(previous_len);
                self.rebuild_all_indexes()?;
                return Err(e);
            }
        }
        Ok(())
    }

    /// Replace documents by position: either all of them or, on error, none.
    pub fn replace_all(&mut self, replacements: Vec<(usize, Value)>) -> DbResult<()> {
        if let Some(ref schema) = self.schema {
            for (_, doc) in &replacements {
                schema.validate(doc)?;
            }
        }

        let previous: Vec<(usize, Value)> = replacements
            .into_iter()
            .map(|(pos, doc)| (pos, std::mem::replace(&mut self.documents[pos], doc)))
            .collect();

        // Uniqueness is checked on the final state, replacements included
        if let Err(e) = self.rebuild_all_indexes() {
            for (pos, doc) in previous {
                self.documents[pos] = doc;
            }
            self.rebuild_all_indexes()?;
            return Err(e);
        }
        Ok(())
    }

    /// Declared schema and indexes, to be persisted.
    pub fn definition(&self) -> CollectionDefinition {
        let index = |field: &String, kind| IndexDefinition {
            field: field.clone(),
            kind,
        };
        let mut indexes: Vec<IndexDefinition> = self
            .hash_indexes
            .keys()
            .map(|f| index(f, IndexKind::Hash))
            .chain(self.unique_indexes.keys().map(|f| index(f, IndexKind::Unique)))
            .chain(self.range_indexes.keys().map(|f| index(f, IndexKind::Range)))
            .collect();
        indexes.sort_by(|a, b| a.field.cmp(&b.field));

        CollectionDefinition {
            schema: self.schema.clone(),
            indexes,
        }
    }

    /// Restore a persisted schema and rebuild its indexes from the documents.
    pub fn apply_definition(&mut self, definition: CollectionDefinition) -> DbResult<()> {
        self.schema = definition.schema;
        for index in definition.indexes {
            match index.kind {
                IndexKind::Hash => self.add_hash_index(&index.field),
                IndexKind::Unique => self.add_unique_index(&index.field)?,
                IndexKind::Range => self.add_range_index(&index.field),
            }
        }
        Ok(())
    }

    /// Find a document by its "id" field. Returns a reference and its position.
    pub fn find_by_id(&self, id: &str) -> Option<(usize, &Value)> {
        // Check if we have a hash or unique index on "id"
        let id_val = Value::String(id.to_string());

        if let Some(idx) = self.unique_indexes.get("id") {
            if let Some(pos) = idx.lookup(&id_val) {
                return self.documents.get(pos).map(|d| (pos, d));
            }
            return None;
        }

        if let Some(idx) = self.hash_indexes.get("id") {
            let positions = idx.lookup(&id_val);
            if let Some(&pos) = positions.first() {
                return self.documents.get(pos).map(|d| (pos, d));
            }
            return None;
        }

        // Linear scan fallback
        for (i, doc) in self.documents.iter().enumerate() {
            if let Some(Value::String(doc_id)) = doc.get("id") {
                if doc_id == id {
                    return Some((i, doc));
                }
            }
        }
        None
    }

    /// Update a document at a given position. Validates against schema and indexes.
    pub fn update(&mut self, pos: usize, new_doc: Value) -> DbResult<()> {
        if pos >= self.documents.len() {
            return Err(DbError::DocumentNotFound(format!("position {}", pos)));
        }

        // Validate schema
        if let Some(ref schema) = self.schema {
            schema.validate(&new_doc)?;
        }

        // Check unique indexes (allowing same position)
        for (_, idx) in &self.unique_indexes {
            if let Some(val) = new_doc.get(&idx.field) {
                idx.check_unique_except(val, pos)?;
            }
        }

        self.documents[pos] = new_doc;

        // Rebuild all indexes (simpler than incremental update)
        self.rebuild_all_indexes()?;

        Ok(())
    }

    /// Delete a document at a given position.
    pub fn delete(&mut self, pos: usize) -> DbResult<Value> {
        if pos >= self.documents.len() {
            return Err(DbError::DocumentNotFound(format!("position {}", pos)));
        }

        let removed = self.documents.remove(pos);

        // Rebuild indexes since positions shifted
        self.rebuild_all_indexes()?;

        Ok(removed)
    }

    /// Add a hash index on a field.
    pub fn add_hash_index(&mut self, field: &str) {
        let mut idx = HashIndex::new(field);
        idx.rebuild(&self.documents);
        self.hash_indexes.insert(field.to_string(), idx);
    }

    /// Add a unique index on a field.
    pub fn add_unique_index(&mut self, field: &str) -> DbResult<()> {
        let mut idx = UniqueIndex::new(field);
        idx.rebuild(&self.documents)?;
        self.unique_indexes.insert(field.to_string(), idx);
        Ok(())
    }

    /// Add a range index on a field (BTreeMap for ordered lookups).
    pub fn add_range_index(&mut self, field: &str) {
        let mut idx = RangeIndex::new(field);
        idx.rebuild(&self.documents);
        self.range_indexes.insert(field.to_string(), idx);
    }

    /// Drop an index on a field (hash, unique, or range).
    pub fn drop_index(&mut self, field: &str) -> bool {
        let a = self.hash_indexes.remove(field).is_some();
        let b = self.unique_indexes.remove(field).is_some();
        let c = self.range_indexes.remove(field).is_some();
        a || b || c
    }

    /// Set a schema for this collection.
    pub fn set_schema(&mut self, schema: Schema) {
        self.schema = Some(schema);
    }

    /// Rebuild all indexes from current documents.
    pub fn rebuild_all_indexes(&mut self) -> DbResult<()> {
        for (_, idx) in &mut self.hash_indexes {
            idx.rebuild(&self.documents);
        }
        for (_, idx) in &mut self.unique_indexes {
            idx.rebuild(&self.documents)?;
        }
        for (_, idx) in &mut self.range_indexes {
            idx.rebuild(&self.documents);
        }
        Ok(())
    }

    /// Update indexes after inserting a document at position `pos`.
    fn update_indexes_for_insert(&mut self, pos: usize, doc: &Value) {
        for (_, idx) in &mut self.hash_indexes {
            if let Some(val) = doc.get(&idx.field) {
                let key = crate::index::hash_index::value_to_index_key(val);
                idx.entries.entry(key).or_default().push(pos);
            }
        }
        for (_, idx) in &mut self.unique_indexes {
            if let Some(val) = doc.get(&idx.field) {
                let key = crate::index::hash_index::value_to_index_key(val);
                idx.entries.insert(key, pos);
            }
        }
        for (_, idx) in &mut self.range_indexes {
            if let Some(val) = doc.get(&idx.field) {
                let key = crate::index::range_index::value_to_sortable_key_pub(val);
                idx.entries.entry(key).or_default().push(pos);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn unique_on_ref(docs: &[Value]) -> Collection {
        let mut col = Collection::new("c");
        col.add_unique_index("ref").unwrap();
        col.insert_all(docs).unwrap();
        col
    }

    #[test]
    fn insert_all_inserts_nothing_when_one_document_fails() {
        let mut col = unique_on_ref(&[json!({"ref": "A"})]);

        assert!(col.insert_all(&[json!({"ref": "B"}), json!({"ref": "A"})]).is_err());

        assert_eq!(col.documents, vec![json!({"ref": "A"})]);
        // "B" must not be left behind in the index
        col.insert(json!({"ref": "B"})).unwrap();
    }

    #[test]
    fn replace_all_changes_nothing_when_it_would_duplicate_a_key() {
        let original = [json!({"ref": "A"}), json!({"ref": "B"})];
        let mut col = unique_on_ref(&original);

        let result = col.replace_all(vec![(0, json!({"ref": "Z"})), (1, json!({"ref": "Z"}))]);

        assert!(result.is_err());
        assert_eq!(col.documents, original);
        assert!(col.insert(json!({"ref": "A"})).is_err());
    }

    #[test]
    fn replace_all_allows_swapping_unique_values() {
        let mut col = unique_on_ref(&[json!({"ref": "A"}), json!({"ref": "B"})]);

        col.replace_all(vec![(0, json!({"ref": "B"})), (1, json!({"ref": "A"}))])
            .unwrap();

        assert_eq!(col.documents[0], json!({"ref": "B"}));
    }

    #[test]
    fn definition_restores_schema_and_indexes() {
        let mut col = unique_on_ref(&[json!({"ref": "A"})]);
        col.add_range_index("n");
        col.set_schema(Schema::from_value(&json!({"n": "int"})).unwrap());

        let mut reloaded = Collection::new("c");
        reloaded.load(col.documents.clone());
        reloaded.apply_definition(col.definition()).unwrap();

        assert!(reloaded.insert(json!({"ref": "A"})).is_err());
        assert!(reloaded.insert(json!({"ref": "B", "n": "x"})).is_err());
        assert!(reloaded.range_indexes.contains_key("n"));
    }
}
