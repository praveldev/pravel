//! Typed metadata attached to controllers and handlers.

use std::{
    any::{Any, TypeId},
    collections::HashMap,
    marker::PhantomData,
};

/// Typed metadata key, the first argument of `SetMetadata` in NestJS.
///
/// Two keys are equal when both the name and `T` are equal.
pub struct MetadataKey<T> {
    name: &'static str,
    marker: PhantomData<fn() -> T>,
}

impl<T: Send + Sync + 'static> MetadataKey<T> {
    /// Creates a key; usable in a `static`.
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            marker: PhantomData,
        }
    }

    /// Returns the identity of this key inside a table.
    fn id(&self) -> KeyId {
        (self.name, TypeId::of::<T>())
    }
}

/// Identity of a key inside a table.
type KeyId = (&'static str, TypeId);

/// A stored value of any type.
type Stored = Box<dyn Any + Send + Sync>;

/// Appends the items of a `Vec<T>` to another one, both stored as `dyn Any`.
type Join = fn(&mut (dyn Any + Send + Sync), Stored);

/// Table of metadata values, what `SetMetadata` writes to in NestJS.
#[derive(Default)]
pub struct Metadata {
    values: HashMap<KeyId, Stored>,
    /// For each list written by `push`, the function that joins it with another list in `merge`.
    joins: HashMap<KeyId, Join>,
}

/// Appends the items of `from` to `into` when both are a `Vec<T>`.
fn join<T: Send + Sync + 'static>(into: &mut (dyn Any + Send + Sync), from: Stored) {
    if let (Some(into), Ok(from)) = (into.downcast_mut::<Vec<T>>(), from.downcast::<Vec<T>>()) {
        into.extend(*from);
    }
}

impl Metadata {
    /// Creates an empty table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Stores a value, replacing the previous one for the same key.
    pub fn insert<T: Send + Sync + 'static>(&mut self, key: &MetadataKey<T>, value: T) {
        self.joins.remove(&key.id());
        self.values.insert(key.id(), Box::new(value));
    }

    /// Adds a value to the list under `key`, which starts empty. `merge` joins two such lists, where it replaces a
    /// value set with `insert`.
    pub fn push<T: Send + Sync + 'static>(&mut self, key: &MetadataKey<Vec<T>>, value: T) {
        let list = self
            .values
            .entry(key.id())
            .or_insert_with(|| Box::new(Vec::<T>::new()));
        if let Some(list) = list.downcast_mut::<Vec<T>>() {
            list.push(value);
        }
        self.joins.insert(key.id(), join::<T>);
    }

    /// Moves every value of `other` into this table. A value replaces the one already stored for the same key,
    /// except for two lists written by `push`, which are joined: the items of `other` follow those already here.
    pub fn merge(&mut self, other: Metadata) {
        let mut joins = other.joins;
        for (id, value) in other.values {
            let theirs = joins.remove(&id);
            let both = theirs.filter(|_| self.joins.contains_key(&id));
            if let (Some(join), Some(mine)) = (both, self.values.get_mut(&id)) {
                join(mine.as_mut(), value);
                continue;
            }
            self.values.insert(id, value);
            match theirs {
                Some(join) => self.joins.insert(id, join),
                None => self.joins.remove(&id),
            };
        }
    }

    /// Returns the value for a key, or `None` when it was not set.
    pub fn get<T: Send + Sync + 'static>(&self, key: &MetadataKey<T>) -> Option<&T> {
        self.values.get(&key.id())?.downcast_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Keys sharing a name but not a type are independent, and inserting twice replaces.
    #[test]
    fn keys_are_typed() {
        let number: MetadataKey<u32> = MetadataKey::new("key");
        let text: MetadataKey<&str> = MetadataKey::new("key");
        let mut metadata = Metadata::new();
        metadata.insert(&number, 1);
        assert_eq!(metadata.get(&text), None);
        metadata.insert(&text, "a");
        metadata.insert(&number, 2);
        assert_eq!(metadata.get(&number), Some(&2));
        assert_eq!(metadata.get(&text), Some(&"a"));
    }

    /// Merging keeps the entries of both tables and lets the merged-in value win for a shared key.
    #[test]
    fn merge_replaces_shared_keys() {
        let first: MetadataKey<u32> = MetadataKey::new("first");
        let second: MetadataKey<u32> = MetadataKey::new("second");
        let mut metadata = Metadata::new();
        metadata.insert(&first, 1);
        let mut other = Metadata::new();
        other.insert(&first, 2);
        other.insert(&second, 3);
        metadata.merge(other);
        assert_eq!(metadata.get(&first), Some(&2));
        assert_eq!(metadata.get(&second), Some(&3));
    }

    /// Pushed values make a list in order, and merging joins two lists but lets a list replace an inserted value.
    #[test]
    fn pushed_lists_are_joined_by_merge() {
        let list: MetadataKey<Vec<u32>> = MetadataKey::new("list");
        let mut metadata = Metadata::new();
        assert_eq!(metadata.get(&list), None);
        metadata.push(&list, 1);
        metadata.push(&list, 2);
        let mut other = Metadata::new();
        other.push(&list, 3);
        metadata.merge(other);
        assert_eq!(metadata.get(&list), Some(&vec![1, 2, 3]));

        let mut inserted = Metadata::new();
        inserted.insert(&list, vec![9]);
        let mut pushed = Metadata::new();
        pushed.push(&list, 4);
        inserted.merge(pushed);
        assert_eq!(inserted.get(&list), Some(&vec![4]));
        let mut again = Metadata::new();
        again.push(&list, 5);
        inserted.merge(again);
        assert_eq!(inserted.get(&list), Some(&vec![4, 5]));
        let mut replaced = Metadata::new();
        replaced.insert(&list, vec![7]);
        inserted.merge(replaced);
        assert_eq!(inserted.get(&list), Some(&vec![7]));
    }
}
