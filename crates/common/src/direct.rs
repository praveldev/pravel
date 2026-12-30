//! Decoding of a JSON body straight from its bytes, without building the [`Value`] of all of it first.
//!
//! It only has to succeed where `decode.rs` gives the same result: after any failure the caller takes the usual
//! way, which also writes the error. Only structs, arrays, options, newtypes, texts, and enum variants without
//! content or with one value are read directly. Everything else, so also struct and tuple variants, maps, flattened
//! and internally tagged or untagged types and what serde buffers, is read as a [`Value`] and handed to the decoder
//! of `decode.rs`. What is left is made to fail by [`Strict`]:
//!
//! - an array where a struct is expected;
//! - an adjacently tagged enum whose two keys are not in ascending order: it depends on the order, and the tree
//!   sorts the keys;
//! - every failure of `serde_json`, also one that the type swallows: it may have consumed what it refused;
//! - a key, or any other text read directly, under which `serde_json` passes a number or a raw value as a map. With
//!   its features `arbitrary_precision` and `raw_value` the tree reads such an object as that.

use std::{any::type_name, cell::Cell, marker::PhantomData};

use serde::{
    Deserialize,
    de::{
        self, DeserializeOwned, DeserializeSeed, Deserializer, EnumAccess, IntoDeserializer,
        MapAccess, SeqAccess, VariantAccess, Visitor,
    },
};
use serde_json::Value;

use crate::{
    decode::{Decoder, RAW_VALUE},
    request::holds_a_container,
};

/// Decodes a JSON object or array into `T`. Returns `None` for any other body and when it cannot be done.
pub(crate) fn decode_json<T: DeserializeOwned>(body: &[u8]) -> Option<T> {
    if !holds_a_container(body) {
        return None;
    }
    let failed = Cell::new(false);
    let mut json = serde_json::Deserializer::from_slice(body);
    let value = T::deserialize(Strict::new(&mut json, &failed)).ok()?;
    json.end().ok()?;
    (!failed.get()).then_some(value)
}

/// Remembers that `serde_json` failed, because the type of the user may drop the error.
fn watch<T, E>(failed: &Cell<bool>, result: Result<T, E>) -> Result<T, E> {
    result.inspect_err(|_| failed.set(true))
}

/// A deserializer, seed or access of `serde_json`, whose rules reach every value below it.
struct Strict<'f, T> {
    /// What does the work.
    inner: T,
    /// Set once anything failed.
    failed: &'f Cell<bool>,
    /// Whether this is a key or the name of a variant, which `decode.rs` reads as text.
    text: bool,
}

impl<'f, T> Strict<'f, T> {
    /// Wraps a value.
    fn new(inner: T, failed: &'f Cell<bool>) -> Self {
        Self {
            inner,
            failed,
            text: false,
        }
    }

    /// Wraps a visitor.
    fn visit<V>(&self, visitor: V) -> Visit<'f, V> {
        Visit {
            visitor,
            failed: self.failed,
            two_fields: false,
        }
    }

    /// Reads the value as a tree, for the decoder of `decode.rs`. Fails on bad syntax.
    fn tree<'de>(self) -> Result<Decoder, T::Error>
    where
        T: Deserializer<'de>,
    {
        let value = watch(self.failed, Value::deserialize(self.inner))?;
        Ok(Decoder {
            value,
            text: self.text,
        })
    }
}

/// Implements the methods for numbers and booleans, and `any`, by handing the value to the decoder of
/// `decode.rs`.
macro_rules! through_the_tree {
    ($($method:ident)*) => {
        $(
            /// Decodes from a tree. Fails as `decode.rs` does.
            fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, D::Error> {
                self.tree()?.$method(visitor).map_err(de::Error::custom)
            }
        )*
    };
}

impl<'de, D: Deserializer<'de>> Deserializer<'de> for Strict<'_, D> {
    type Error = D::Error;

    through_the_tree! {
        deserialize_any deserialize_bool deserialize_i8 deserialize_i16 deserialize_i32 deserialize_i64
        deserialize_i128 deserialize_u8 deserialize_u16 deserialize_u32 deserialize_u64 deserialize_u128
        deserialize_f32 deserialize_f64
    }

    serde::forward_to_deserialize_any! {
        char bytes byte_buf unit unit_struct map ignored_any
    }

    /// Reads a field name, or any other text: `serde_json` takes nothing but a string. Fails as it and the
    /// visitor do.
    fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, D::Error> {
        let visitor = self.visit(visitor);
        watch(self.failed, self.inner.deserialize_str(visitor))
    }

    /// Reads a text, as [`Self::deserialize_identifier`].
    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, D::Error> {
        self.deserialize_identifier(visitor)
    }

    /// Reads a text, as [`Self::deserialize_identifier`].
    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, D::Error> {
        self.deserialize_identifier(visitor)
    }

    /// Reads an array. Fails for anything else, and as the visitor does.
    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, D::Error> {
        let visitor = self.visit(visitor);
        watch(self.failed, self.inner.deserialize_seq(visitor))
    }

    /// Reads an array, as [`Self::deserialize_seq`].
    fn deserialize_tuple<V: Visitor<'de>>(
        self,
        _length: usize,
        visitor: V,
    ) -> Result<V::Value, D::Error> {
        self.deserialize_seq(visitor)
    }

    /// Reads an array, as [`Self::deserialize_seq`].
    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _length: usize,
        visitor: V,
    ) -> Result<V::Value, D::Error> {
        self.deserialize_seq(visitor)
    }

    /// Reads the fields of a struct from an object. Fails for anything else, and as the visitor does.
    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, D::Error> {
        let mut visitor = self.visit(visitor);
        visitor.two_fields = fields.len() == 2;
        watch(self.failed, self.inner.deserialize_map(visitor))
    }

    /// Visits `None` for null, otherwise `Some` of the value.
    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, D::Error> {
        let visitor = self.visit(visitor);
        watch(self.failed, self.inner.deserialize_option(visitor))
    }

    /// Decodes the inner value. `RawValue` gets its text from the tree.
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, D::Error> {
        if name == RAW_VALUE {
            let tree = self.tree()?;
            return tree
                .deserialize_newtype_struct(name, visitor)
                .map_err(de::Error::custom);
        }
        visitor.visit_newtype_struct(self)
    }

    /// Reads a variant. Fails as `serde_json` and the visitor do.
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, D::Error> {
        let visitor = self.visit(visitor);
        watch(
            self.failed,
            self.inner.deserialize_enum(name, variants, visitor),
        )
    }
}

/// A visitor of the target type.
struct Visit<'f, V> {
    /// Takes what is read.
    visitor: V,
    /// Set once anything failed.
    failed: &'f Cell<bool>,
    /// Whether this is a struct with two fields, whose keys may have to be in ascending order.
    two_fields: bool,
}

impl<'de, V: Visitor<'de>> Visitor<'de> for Visit<'_, V> {
    type Value = V::Value;

    /// Says what the visitor expects.
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.visitor.expecting(f)
    }

    /// Hands over a field name. A borrowed one arrives here too, by default, and so is not borrowed.
    fn visit_str<E: de::Error>(self, value: &str) -> Result<V::Value, E> {
        if value.starts_with("$serde_json::private::") {
            return Err(E::custom("a key of serde_json"));
        }
        self.visitor.visit_str(value)
    }

    /// Hands over a missing option. Fails as the visitor does.
    fn visit_none<E: de::Error>(self) -> Result<V::Value, E> {
        self.visitor.visit_none()
    }

    /// Hands over the value of an option. Fails as the visitor does.
    fn visit_some<D: Deserializer<'de>>(self, value: D) -> Result<V::Value, D::Error> {
        self.visitor.visit_some(Strict::new(value, self.failed))
    }

    /// Hands over an array. Fails as the visitor does.
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<V::Value, A::Error> {
        self.visitor.visit_seq(Strict::new(seq, self.failed))
    }

    /// Hands over an object. Fails as the visitor and [`Entries`] do.
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<V::Value, A::Error> {
        self.visitor.visit_map(Entries {
            map,
            failed: self.failed,
            two_fields: self.two_fields,
            last: None,
        })
    }

    /// Hands over a variant. Fails as the visitor does.
    fn visit_enum<A: EnumAccess<'de>>(self, data: A) -> Result<V::Value, A::Error> {
        self.visitor.visit_enum(Strict::new(data, self.failed))
    }
}

impl<'de, S: DeserializeSeed<'de>> DeserializeSeed<'de> for Strict<'_, S> {
    type Value = S::Value;

    /// Decodes with the rules kept. Fails as the seed does.
    fn deserialize<D: Deserializer<'de>>(self, value: D) -> Result<S::Value, D::Error> {
        self.inner.deserialize(Strict {
            inner: value,
            failed: self.failed,
            text: self.text,
        })
    }
}

impl<'de, A: SeqAccess<'de>> SeqAccess<'de> for Strict<'_, A> {
    type Error = A::Error;

    /// Decodes the next element. Fails as it does.
    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, A::Error> {
        let seed = Strict::new(seed, self.failed);
        watch(self.failed, self.inner.next_element_seed(seed))
    }
}

/// The entries of an object.
struct Entries<'de, 'f, A> {
    /// Reads them.
    map: A,
    /// Set once anything failed.
    failed: &'f Cell<bool>,
    /// Whether this is a struct with two fields.
    two_fields: bool,
    /// The key read last, when the order is checked.
    last: Option<&'de str>,
}

impl<'de, A: MapAccess<'de>> MapAccess<'de> for Entries<'de, '_, A> {
    type Error = A::Error;

    /// Decodes the next key. A struct of two fields that reads its keys with a seed of its own may be an
    /// adjacently tagged enum: then fails for a key that is escaped or not greater than the one before. A derived
    /// struct reads them without a seed, which `next_key` writes as `PhantomData`.
    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, A::Error> {
        let mut seed = Strict::new(seed, self.failed);
        seed.text = true;
        // Rust does not guarantee the text of `type_name`. Should it change, derived structs of two fields only take
        // the slower path for unordered keys; `tagged_and_flattened_types_take_any_order` then fails.
        if !self.two_fields || type_name::<K>().starts_with("core::marker::PhantomData<") {
            return watch(self.failed, self.map.next_key_seed(seed));
        }
        let Some(key) = watch(self.failed, self.map.next_key::<&'de str>())? else {
            return Ok(None);
        };
        if self.last.replace(key).is_some_and(|last| last >= key) {
            self.failed.set(true);
            return Err(de::Error::custom("keys out of order"));
        }
        let key: de::value::StrDeserializer<'_, A::Error> = key.into_deserializer();
        seed.deserialize(key).map(Some)
    }

    /// Decodes the value of that key. Fails as the seed does.
    fn next_value_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<T::Value, A::Error> {
        let seed = Strict::new(seed, self.failed);
        watch(self.failed, self.map.next_value_seed(seed))
    }
}

impl<'de, 'f, A: EnumAccess<'de>> EnumAccess<'de> for Strict<'f, A> {
    type Error = A::Error;
    type Variant = Strict<'f, A::Variant>;

    /// Decodes the name of the variant. Fails as the seed does.
    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), A::Error> {
        let mut seed = Strict::new(seed, self.failed);
        seed.text = true;
        let (name, content) = watch(self.failed, self.inner.variant_seed(seed))?;
        Ok((name, Strict::new(content, self.failed)))
    }
}

impl<'de, A: VariantAccess<'de>> Strict<'_, A> {
    /// Reads the content of a variant as a tree. Fails on bad syntax and when there is none.
    fn content(self) -> Result<Decoder, A::Error> {
        let content = self.inner.newtype_variant_seed(PhantomData::<Value>);
        Ok(Decoder {
            value: watch(self.failed, content)?,
            text: false,
        })
    }
}

impl<'de, A: VariantAccess<'de>> VariantAccess<'de> for Strict<'_, A> {
    type Error = A::Error;

    /// Accepts no content, or null. Fails for anything else.
    fn unit_variant(self) -> Result<(), A::Error> {
        watch(self.failed, self.inner.unit_variant())
    }

    /// Decodes the content. Fails as the seed does.
    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value, A::Error> {
        let seed = Strict::new(seed, self.failed);
        watch(self.failed, self.inner.newtype_variant_seed(seed))
    }

    /// Decodes the content from a tree. Fails as `decode.rs` does.
    fn tuple_variant<V: Visitor<'de>>(
        self,
        _length: usize,
        visitor: V,
    ) -> Result<V::Value, A::Error> {
        let content = self.content()?;
        content.deserialize_seq(visitor).map_err(de::Error::custom)
    }

    /// Decodes the content from a tree. Fails as `decode.rs` does.
    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, A::Error> {
        let content = self.content()?;
        content
            .deserialize_struct("", fields, visitor)
            .map_err(de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{BTreeMap, HashMap},
        fmt::Debug,
    };

    use super::*;
    use crate::decode::decode;
    /// Compares both ways on one body. Returns whether the direct way was taken; when it was, the usual way must
    /// give the same value.
    fn same<T: DeserializeOwned + Debug>(body: &str) -> bool {
        let Some(direct) = decode_json::<T>(body.as_bytes()) else {
            return false;
        };
        let tree: Value = serde_json::from_str(body).unwrap();
        let usual: T = decode(tree, false, None).unwrap();
        assert_eq!(format!("{direct:?}"), format!("{usual:?}"), "{body}");
        true
    }

    /// One line of an order.
    #[derive(Debug, Deserialize)]
    #[allow(dead_code)]
    struct Item {
        product: u32,
        quantity: i64,
    }

    /// A struct with the shapes of an ordinary body.
    #[derive(Debug, Deserialize)]
    #[allow(dead_code)]
    struct Order {
        customer: String,
        items: Vec<Item>,
        note: Option<String>,
        price: Option<f32>,
        pair: Option<(u8, bool)>,
    }

    /// A newtype.
    #[derive(Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
    struct Id(String);

    /// An enum of every shape.
    #[derive(Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
    #[allow(dead_code)]
    enum Shape {
        Dot,
        Circle(u32),
        Line(i32, i32),
        Rect { w: u32 },
        Item(Box<Id>),
    }

    /// An ordinary body is read directly, in any order of the fields.
    #[test]
    fn ordinary_bodies_are_read_directly() {
        assert!(same::<Order>(
            r#" {"items":[{"product":1,"quantity":-2}],"customer":"a\n","price":0.1,"pair":[1,true],"x":[{}]} "#
        ));
        assert!(same::<Vec<Shape>>(
            r#"["Dot",{"Circle":1},{"Line":[1,2]},{"Rect":{"w":1}},{"Item":"a"},{"Dot":null}]"#
        ));
        assert!(same::<BTreeMap<Id, u32>>(r#"{"a":1,"b":2}"#));
        assert!(same::<HashMap<Shape, u8>>(r#"{"Dot":1}"#));
        assert!(same::<Value>(
            r#"{"a":[1,-2,1.5,1e2,null,true,"x",{}],"b":18446744073709551616}"#
        ));
        assert!(same::<Vec<i128>>("[-1,18446744073709551615]"));
        assert!(same::<Vec<f32>>("[0.1,16777217,3.4028235677973366e38]"));
    }

    /// A struct is never read from an array, wherever it is (F1).
    #[test]
    fn a_struct_from_an_array_is_left() {
        assert!(!same::<Item>("[1,2]"));
        assert!(!same::<Vec<Item>>("[[1,2]]"));
        assert!(!same::<Option<Item>>("[1,2]"));
        assert!(!same::<BTreeMap<String, Item>>(r#"{"a":[1,2]}"#));
        assert!(!same::<Order>(r#"{"customer":"a","items":[[1,2]]}"#));
        assert!(!same::<Vec<Shape>>(r#"[{"Rect":[1]}]"#));
        /// A newtype around a struct.
        #[derive(Debug, Deserialize)]
        #[allow(dead_code)]
        struct Wrapper(Item);
        /// A variant holding a struct.
        #[derive(Debug, Deserialize)]
        #[allow(dead_code)]
        enum Choice {
            One(Item),
            Two(Item, u8),
        }
        assert!(!same::<Vec<Wrapper>>("[[1,2]]"));
        assert!(!same::<Choice>(r#"{"One":[1,2]}"#));
        assert!(!same::<Choice>(r#"{"Two":[[1,2],3]}"#));
    }

    /// Asks for its text as `serde_json::value::RawValue` does, whose feature is not on here.
    #[derive(Debug)]
    struct Raw;

    impl<'de> Deserialize<'de> for Raw {
        /// Accepts any value once it is asked for under that name.
        fn deserialize<D: Deserializer<'de>>(value: D) -> Result<Self, D::Error> {
            value.deserialize_newtype_struct(RAW_VALUE, AnyNewtype)
        }
    }

    /// Takes whatever a newtype holds.
    struct AnyNewtype;

    impl<'de> Visitor<'de> for AnyNewtype {
        type Value = Raw;

        /// Names what is read.
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("anything")
        }

        /// Ignores the content. Fails on bad syntax.
        fn visit_newtype_struct<D: Deserializer<'de>>(self, value: D) -> Result<Raw, D::Error> {
            de::IgnoredAny::deserialize(value).map(|_| Raw)
        }
    }

    /// What the tree reads differently, or refuses, is left to it.
    #[test]
    fn differences_are_left_to_the_usual_way() {
        for body in [
            "5", "\"a\"", "null", "", " ", "[1] x", "[1,]", "[1", "[1e999]",
        ] {
            // `arbitrary_precision` lets the tree hold `1e999`; then it may be taken.
            let tree = serde_json::from_str::<Value>(body);
            let container = holds_a_container(body.as_bytes());
            assert_eq!(same::<Value>(body), container && tree.is_ok(), "{body}");
        }
        // With `raw_value` the tree hands a map over, which this type refuses.
        let raw = decode::<Raw>(serde_json::json!({"a": 1}), false, None);
        assert_eq!(same::<Raw>(r#"{"a":1}"#), raw.is_ok());
        // `arbitrary_precision` keeps every digit in the tree; without it the number is no integer there.
        let big = serde_json::from_str::<Value>("[18446744073709551616]").unwrap();
        let big = decode::<Vec<u128>>(big, false, None);
        assert_eq!(same::<Vec<u128>>("[18446744073709551616]"), big.is_ok());
        assert!(!same::<Vec<u64>>("[1.0]"));
        assert!(!same::<Item>(r#"{"product":1,"product":2,"quantity":1}"#));
        // Maps are read through the tree, so whatever the tree does is done.
        assert!(same::<HashMap<u32, u32>>(r#"{"1":1}"#));
        assert!(same::<Vec<HashMap<Option<u8>, u8>>>(r#"[{"1":1}]"#));
        assert!(same::<HashMap<String, u32>>(r#"{"a":1,"a":2}"#));
        assert!(same::<Value>(r#"{"b":1,"a":2}"#));
        // The key under which `arbitrary_precision` passes a number makes a number of the object in the tree.
        let literal = r#"{"$serde_json::private::Number":"1"}"#;
        let tree = serde_json::from_str::<Value>(literal).unwrap();
        let map = decode::<HashMap<String, String>>(tree, false, None);
        assert_eq!(same::<HashMap<String, String>>(literal), map.is_ok());
        // An unknown field is as deep as the parser allows, and no deeper.
        let deep = |depth: usize| {
            let (open, close) = ("[".repeat(depth), "]".repeat(depth));
            format!(r#"{{"product":1,"quantity":1,"x":{open}{close}}}"#)
        };
        assert!(same::<Item>(&deep(126)));
        assert!(!same::<Item>(&deep(127)));
    }

    /// Structs, also of two fields, tagged enums and flattened structs take keys in any order.
    #[test]
    fn tagged_and_flattened_types_take_any_order() {
        /// A tagged enum.
        #[derive(Debug, Deserialize)]
        #[serde(tag = "kind")]
        #[allow(dead_code)]
        enum Tagged {
            A { n: u8 },
        }
        /// A struct with a flattened map.
        #[derive(Debug, Deserialize)]
        #[allow(dead_code)]
        struct Flat {
            id: u32,
            #[serde(flatten)]
            rest: BTreeMap<String, Value>,
        }
        assert!(same::<Vec<Tagged>>(r#"[{"n":1,"kind":"A"}]"#));
        assert!(same::<Flat>(r#"{"id":2,"b":1,"a":1}"#));
        assert!(!same::<Vec<Flat>>(r#"[[2]]"#));
        assert!(same::<Item>(r#"{"product":1,"quantity":1}"#));
        // Two fields, as an adjacently tagged enum has; a derived struct is told apart from it.
        assert!(same::<Item>(r#"{"quantity":1,"product":1}"#));
        assert!(same::<Order>(r#"{"items":[],"note":null,"customer":"a"}"#));
    }

    /// A type that asks for a string borrowed from the body fails as it does with the tree.
    #[test]
    fn nothing_is_borrowed_from_the_body() {
        /// Reads a `&str` and copies it.
        #[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
        struct Borrowing;
        impl<'de> Deserialize<'de> for Borrowing {
            /// Fails unless the string can be borrowed.
            fn deserialize<D: Deserializer<'de>>(value: D) -> Result<Self, D::Error> {
                <&str>::deserialize(value).map(|_| Self)
            }
        }
        assert!(!same::<Vec<Borrowing>>(r#"["a"]"#));
        assert!(!same::<BTreeMap<Borrowing, u8>>(r#"{"a":1}"#));
    }

    /// Reads a value, or its default when that fails, as `#[serde(deserialize_with = "or_default")]` does.
    fn or_default<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(
        value: D,
    ) -> Result<T, D::Error> {
        Ok(T::deserialize(value).unwrap_or_default())
    }

    /// An error that the type swallows does not let a body through that cannot be parsed.
    #[test]
    fn a_swallowed_error_of_the_parser_is_not_lost() {
        /// A number that may be anything.
        #[derive(Debug, Deserialize)]
        #[allow(dead_code)]
        struct Number {
            #[serde(deserialize_with = "or_default")]
            x: f64,
        }
        /// A text that may be anything.
        #[derive(Debug, Deserialize)]
        #[allow(dead_code)]
        struct Text {
            #[serde(deserialize_with = "or_default")]
            x: String,
        }
        for body in [
            &br#"{"x":1e999}"#[..],
            br#"{"x":"\ud800"}"#,
            b"{\"x\":\"\xff\"}",
            br#"{"x":nux}"#,
        ] {
            // `arbitrary_precision` lets the tree hold `1e999`, which the type then swallows there too.
            let parses = serde_json::from_slice::<Value>(body).is_ok();
            assert!(parses || decode_json::<Number>(body).is_none(), "{body:?}");
            assert!(parses || decode_json::<Text>(body).is_none(), "{body:?}");
        }
        assert!(same::<Number>(r#"{"x":"a"}"#));
        /// An adjacently tagged enum, which is refused when its content comes first.
        #[derive(Debug, Deserialize)]
        #[serde(tag = "kind", content = "value")]
        #[allow(dead_code)]
        enum Kind {
            A(u8),
        }
        /// Parts that may be anything.
        #[derive(Debug, Deserialize)]
        #[allow(dead_code)]
        struct Parts {
            #[serde(deserialize_with = "or_default")]
            list: Vec<u8>,
            #[serde(deserialize_with = "or_default")]
            item: Option<Kind>,
            last: u8,
        }
        for body in [
            r#"{"list":[1,nux],"item":null,"last":1}"#,
            r#"{"list":[1 2],"item":null,"last":1}"#,
            // A refusal that is swallowed counts too: the tree reads this item.
            r#"{"list":[],"item":{"value":1,"kind":"A"},"last":1}"#,
        ] {
            assert!(decode_json::<Parts>(body.as_bytes()).is_none(), "{body}");
        }
    }

    /// A key under which `serde_json` passes a number or a raw value is left to the tree, which may read it as
    /// that, depending on the features of `serde_json`.
    #[test]
    fn a_key_of_serde_json_is_left() {
        /// A struct of which every field may be missing.
        #[derive(Debug, Deserialize)]
        #[allow(dead_code)]
        struct Optional {
            a: Option<u8>,
        }
        for body in [
            r#"{"$serde_json::private::RawValue":"{\"a\":5}"}"#,
            r#"{"$serde_json::private::RawValue":5}"#,
            r#"{"$serde_json::private::Number":"1"}"#,
            r#"{"\u0024serde_json::private::Number":"1"}"#,
        ] {
            assert!(!same::<Optional>(body), "{body}");
            assert!(!same::<Vec<Optional>>(&format!("[{body}]")), "{body}");
        }
    }

    /// An adjacently tagged enum reads its two keys in the order of the tree (both orders of both cases).
    #[test]
    fn an_adjacently_tagged_enum_keeps_the_order_of_the_tree() {
        /// The content sorts after the tag.
        #[derive(Debug, Deserialize)]
        #[serde(tag = "kind", content = "value")]
        #[allow(dead_code)]
        enum Kind {
            A(Item),
        }
        /// The content sorts before the tag.
        #[derive(Debug, Deserialize)]
        #[serde(tag = "type", content = "data")]
        #[allow(dead_code)]
        enum Type {
            A(i128),
        }
        for body in [
            r#"{"value":[1,2],"kind":"A"}"#,
            r#"{"kind":"A","value":[1,2]}"#,
            r#"{"type":"A","data":5}"#,
            r#"{"data":5,"type":"A"}"#,
        ] {
            let tree: Value = serde_json::from_str(body).unwrap();
            let kind = decode::<Kind>(tree.clone(), false, None).is_ok();
            let number = decode::<Type>(tree, false, None).is_ok();
            assert!(
                kind || decode_json::<Kind>(body.as_bytes()).is_none(),
                "{body}"
            );
            assert!(
                number || decode_json::<Type>(body.as_bytes()).is_none(),
                "{body}"
            );
        }
        // The values agree too, and the form with the content first is not taken.
        assert!(same::<Kind>(
            r#"{"kind":"A","value":{"product":1,"quantity":1}}"#
        ));
        assert!(!same::<Kind>(
            r#"{"value":{"product":1,"quantity":1},"kind":"A"}"#
        ));
    }

    /// A key that asks to be a number or a boolean is parsed, as in the tree.
    #[test]
    fn a_key_is_parsed_as_in_the_tree() {
        /// Says whether it was given a number.
        #[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
        struct Key(bool);
        impl<'de> Deserialize<'de> for Key {
            /// Asks for a number. Fails for anything else than a number or a text.
            fn deserialize<D: Deserializer<'de>>(value: D) -> Result<Self, D::Error> {
                value.deserialize_u32(Key(false))
            }
        }
        impl<'de> Visitor<'de> for Key {
            type Value = Key;

            /// Names what is read.
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a key")
            }

            /// Takes a number.
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Key, E> {
                Ok(Key(true))
            }

            /// Takes a text.
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Key, E> {
                Ok(Key(false))
            }
        }
        assert!(decode_json::<BTreeMap<Key, u8>>(br#"{"abc":1}"#).is_none());
        assert!(same::<BTreeMap<Key, u8>>(r#"{"1":1}"#));
    }

    /// Unknown fields may hold objects in any order.
    #[test]
    fn an_unknown_field_does_not_stop_it() {
        assert!(same::<Order>(
            r#"{"customer":"a","x":{"b":1,"a":2},"items":[]}"#
        ));
    }

    /// Bytes that are no text, and a byte order mark, are left to the usual way.
    #[test]
    fn bytes_that_are_not_json_text_are_left() {
        assert!(decode_json::<Value>(b"[\"\xff\"]").is_none());
        assert!(decode_json::<Value>(b"{\"\xff\":1}").is_none());
        assert!(decode_json::<Item>(b"{\"product\":1,\"quantity\":1,\"x\":\"\xff\"}").is_none());
        assert!(decode_json::<Value>(b"\xef\xbb\xbf[1]").is_none());
    }

    /// A recursive type as deep as the parser allows fits on the stack of a test, which is that of a worker.
    #[test]
    fn a_deep_value_fits_the_stack() {
        /// A list of lists.
        #[derive(Debug, Deserialize)]
        #[allow(dead_code)]
        struct Node {
            next: Option<Box<Node>>,
        }
        let body = format!("{}null{}", r#"{"next":"#.repeat(127), "}".repeat(127));
        assert!(same::<Node>(&body));
    }
}
