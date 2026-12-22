//! Reading metadata from handlers and controllers.

use pravel_common::{ClassInfo, HandlerInfo, Metadata, MetadataKey};

/// Reads metadata attached with `set_metadata` (`Reflector`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Reflector;

/// Private building block of the sealed trait [`MetadataTarget`].
mod sealed {
    /// Implemented for the two kinds of target and for nothing else.
    pub trait Sealed {}
}

/// Anything carrying metadata: [`HandlerInfo`] and [`ClassInfo`]. Sealed.
pub trait MetadataTarget: sealed::Sealed {
    /// Returns the metadata table.
    fn metadata(&self) -> &Metadata;
}

impl sealed::Sealed for HandlerInfo {}

impl MetadataTarget for HandlerInfo {
    /// Returns the handler metadata.
    fn metadata(&self) -> &Metadata {
        self.metadata()
    }
}

impl sealed::Sealed for ClassInfo {}

impl MetadataTarget for ClassInfo {
    /// Returns the controller metadata.
    fn metadata(&self) -> &Metadata {
        self.metadata()
    }
}

impl Reflector {
    /// Returns the value set on one target, or `None` (`get`).
    pub fn get<'a, T: Send + Sync + 'static>(
        &self,
        key: &MetadataKey<T>,
        target: &'a dyn MetadataTarget,
    ) -> Option<&'a T> {
        target.metadata().get(key)
    }

    /// Returns the first value found, in target order (`getAllAndOverride`). Pass the handler before the class.
    pub fn get_all_and_override<'a, T: Send + Sync + 'static>(
        &self,
        key: &MetadataKey<T>,
        targets: &[&'a dyn MetadataTarget],
    ) -> Option<&'a T> {
        targets.iter().find_map(|target| self.get(key, *target))
    }

    /// Concatenates list values from every target, in target order (`getAllAndMerge`).
    pub fn get_all_and_merge<T: Clone + Send + Sync + 'static>(
        &self,
        key: &MetadataKey<Vec<T>>,
        targets: &[&dyn MetadataTarget],
    ) -> Vec<T> {
        targets
            .iter()
            .filter_map(|target| self.get(key, *target))
            .flatten()
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Override returns the first value found; merge concatenates in target order.
    #[test]
    fn override_and_merge() {
        let key: MetadataKey<Vec<u8>> = MetadataKey::new("key");
        let table = |values: &[u8]| {
            let mut metadata = Metadata::new();
            metadata.insert(&key, values.to_vec());
            metadata
        };
        let handler = HandlerInfo::new("handler", table(&[1]));
        let class = ClassInfo::new("class", table(&[2, 3]));
        let bare = HandlerInfo::new("bare", Metadata::new());
        let reflector = Reflector;
        let get = |targets: &[&dyn MetadataTarget]| {
            reflector.get_all_and_override(&key, targets).cloned()
        };
        assert_eq!(get(&[&handler, &class]), Some(vec![1]));
        assert_eq!(get(&[&bare, &class]), Some(vec![2, 3]));
        assert_eq!(get(&[&bare]), None);
        let merged = reflector.get_all_and_merge(&key, &[&handler, &bare, &class]);
        assert_eq!(merged, [1, 2, 3]);
    }
}
