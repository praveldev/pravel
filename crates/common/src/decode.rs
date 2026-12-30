//! Decoding of a [`Value`] into a type of the user, for `DeserializePipe` and so for every typed argument.
//!
//! The decoder is a small serde `Deserializer` around `Value`. It differs from `serde_json::from_value` in three
//! ways:
//!
//! - a struct is never built from an array, at any depth (serde would take the fields in order). The exception is
//!   what serde buffers before it decides: the content of an untagged enum, of an internally or adjacently tagged
//!   enum, and of `#[serde(flatten)]`. Serde reads that buffer itself, and the decoder is not asked. A struct in
//!   such a place may still be built from an array, and an error there has no path below the buffered value;
//! - an error starts with the path of the field, as in `items[3].quantity: invalid type: ...`;
//! - in text mode, used for query, path and header values, a string is converted to the number or boolean that
//!   the target type asks for, as `serde_urlencoded` did.

use std::{fmt, vec};

use serde::{
    Deserialize,
    de::{
        self, DeserializeOwned, DeserializeSeed, Deserializer, EnumAccess, MapAccess, SeqAccess,
        Unexpected, VariantAccess, Visitor,
    },
};
use serde_json::{Map, Value};

/// Decodes `value` into `T`. With `text`, strings are converted to numbers and booleans on demand. With a `name`,
/// the path of an error starts with it. Fails with the message of the first mistake.
pub(crate) fn decode<T: DeserializeOwned>(
    value: Value,
    text: bool,
    name: Option<&str>,
) -> Result<T, String> {
    T::deserialize(Decoder { value, text }).map_err(|error| {
        match name {
            Some(name) => error.at(Segment::Key(name.to_owned())),
            None => error,
        }
        .to_string()
    })
}

/// One step of the path to a field.
#[derive(Debug)]
enum Segment {
    /// A key of an object.
    Key(String),
    /// A position in an array.
    Index(usize),
}

/// A mistake in the value, with the path to the field that has it.
#[derive(Debug)]
pub(crate) struct DecodeError {
    /// From the outermost value to the field. Built from the end, while the error travels outwards.
    path: Vec<Segment>,
    /// What is wrong.
    message: String,
}

impl DecodeError {
    /// Puts a step at the start of the path.
    fn at(mut self, segment: Segment) -> Self {
        self.path.insert(0, segment);
        self
    }
}

impl fmt::Display for DecodeError {
    /// Writes the path, a colon and the message; only the message when the path is empty.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (position, segment) in self.path.iter().enumerate() {
            match segment {
                Segment::Key(key) if position == 0 => write!(f, "{key}")?,
                Segment::Key(key) => write!(f, ".{key}")?,
                Segment::Index(index) => write!(f, "[{index}]")?,
            }
        }
        if !self.path.is_empty() {
            f.write_str(": ")?;
        }
        f.write_str(&self.message)
    }
}

impl std::error::Error for DecodeError {}

impl de::Error for DecodeError {
    /// Creates an error at the current value, with an empty path.
    fn custom<T: fmt::Display>(message: T) -> Self {
        Self {
            path: Vec::new(),
            message: message.to_string(),
        }
    }
}

/// Describes a value for the messages of serde.
fn unexpected(value: &Value) -> Unexpected<'_> {
    match value {
        Value::Null => Unexpected::Unit,
        Value::Bool(flag) => Unexpected::Bool(*flag),
        Value::Number(number) => match (number.as_u64(), number.as_i64(), number.as_f64()) {
            (Some(unsigned), _, _) => Unexpected::Unsigned(unsigned),
            (None, Some(signed), _) => Unexpected::Signed(signed),
            (None, None, Some(float)) => Unexpected::Float(float),
            (None, None, None) => Unexpected::Other("number"),
        },
        Value::String(text) => Unexpected::Str(text),
        Value::Array(_) => Unexpected::Seq,
        Value::Object(_) => Unexpected::Map,
    }
}

/// The name under which `serde_json::value::RawValue` asks for its text.
pub(crate) const RAW_VALUE: &str = "$serde_json::private::RawValue";

/// A value on its way into a type.
pub(crate) struct Decoder {
    /// The value, consumed by decoding.
    pub(crate) value: Value,
    /// Whether strings may be converted to numbers and booleans.
    pub(crate) text: bool,
}

/// Implements the methods for the types that text mode converts: a string is parsed, anything else is read as is.
macro_rules! parsed {
    ($($method:ident $visit:ident $ty:ty;)*) => {
        $(
            /// Parses a string in text mode, otherwise reads the value as it is.
            fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DecodeError> {
                match self.value {
                    Value::String(text) if self.text => {
                        let parsed: $ty = text.parse().map_err(de::Error::custom)?;
                        visitor.$visit(parsed)
                    }
                    Value::Number(number) => number.$method(visitor).map_err(de::Error::custom),
                    value => Decoder { value, text: self.text }.deserialize_any(visitor),
                }
            }
        )*
    };
}

impl<'de> Deserializer<'de> for Decoder {
    type Error = DecodeError;

    /// Visits the value as it is.
    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DecodeError> {
        match self.value {
            Value::Null => visitor.visit_unit(),
            Value::Bool(flag) => visitor.visit_bool(flag),
            // The number reads itself, so that features of serde_json such as `arbitrary_precision` keep working.
            Value::Number(number) => number.deserialize_any(visitor).map_err(de::Error::custom),
            Value::String(text) => visitor.visit_string(text),
            Value::Array(items) => visit_array(items, self.text, visitor),
            Value::Object(fields) => visit_object(fields, self.text, visitor),
        }
    }

    parsed! {
        deserialize_bool visit_bool bool;
        deserialize_i8 visit_i8 i8;
        deserialize_i16 visit_i16 i16;
        deserialize_i32 visit_i32 i32;
        deserialize_i64 visit_i64 i64;
        deserialize_i128 visit_i128 i128;
        deserialize_u8 visit_u8 u8;
        deserialize_u16 visit_u16 u16;
        deserialize_u32 visit_u32 u32;
        deserialize_u64 visit_u64 u64;
        deserialize_u128 visit_u128 u128;
        deserialize_f32 visit_f32 f32;
        deserialize_f64 visit_f64 f64;
    }

    /// Visits `None` for null, otherwise `Some` of the value.
    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DecodeError> {
        match self.value {
            Value::Null => visitor.visit_none(),
            _ => visitor.visit_some(self),
        }
    }

    /// Decodes the inner value. `serde_json::value::RawValue` is a newtype with a special name; `Value` itself
    /// knows how to hand its text over, so it is asked to.
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, DecodeError> {
        if name == RAW_VALUE {
            return self
                .value
                .deserialize_newtype_struct(name, visitor)
                .map_err(de::Error::custom);
        }
        visitor.visit_newtype_struct(self)
    }

    /// Builds the struct from an object. An array is refused, whatever the number of its elements.
    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, DecodeError> {
        match self.value {
            Value::Array(_) => Err(de::Error::custom("expected an object")),
            _ => self.deserialize_any(visitor),
        }
    }

    /// Reads a string as a unit variant, and an object with one entry as a variant with content.
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, DecodeError> {
        match self.value {
            Value::String(variant) => visitor.visit_enum(Variant {
                name: variant,
                value: None,
                text: self.text,
            }),
            Value::Object(fields) if fields.len() == 1 => match fields.into_iter().next() {
                Some((name, value)) => visitor.visit_enum(Variant {
                    name,
                    value: Some(value),
                    text: self.text,
                }),
                None => Err(de::Error::custom("expected a variant")),
            },
            other => Err(de::Error::invalid_type(
                unexpected(&other),
                &"a string or an object with one entry",
            )),
        }
    }

    /// Reads an array. In text mode an object is read as its `(key, value)` pairs, in key order, with a repeated
    /// key giving one pair for each value, so that `Vec<(String, String)>` can take a whole query string.
    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DecodeError> {
        match self.value {
            Value::Object(fields) if self.text => {
                let pair = |key: &String, value: Value| {
                    Value::Array(vec![Value::String(key.clone()), value])
                };
                let mut pairs = Vec::with_capacity(fields.len());
                for (key, value) in fields {
                    match value {
                        Value::Array(values) => {
                            pairs.extend(values.into_iter().map(|value| pair(&key, value)));
                        }
                        value => pairs.push(pair(&key, value)),
                    }
                }
                visit_array(pairs, true, visitor)
            }
            value => Decoder {
                value,
                text: self.text,
            }
            .deserialize_any(visitor),
        }
    }

    serde::forward_to_deserialize_any! {
        char str string bytes byte_buf unit unit_struct tuple tuple_struct map identifier
        ignored_any
    }
}

/// Visits an array, and checks that the visitor took every element.
fn visit_array<'de, V: Visitor<'de>>(
    items: Vec<Value>,
    text: bool,
    visitor: V,
) -> Result<V::Value, DecodeError> {
    let length = items.len();
    let mut elements = Elements {
        items: items.into_iter(),
        index: 0,
        text,
    };
    let value = visitor.visit_seq(&mut elements)?;
    if elements.items.len() == 0 {
        Ok(value)
    } else {
        Err(de::Error::invalid_length(length, &"fewer elements"))
    }
}

/// Visits an object, and checks that the visitor took every field.
fn visit_object<'de, V: Visitor<'de>>(
    fields: Map<String, Value>,
    text: bool,
    visitor: V,
) -> Result<V::Value, DecodeError> {
    let length = fields.len();
    let mut entries = Entries {
        fields: fields.into_iter(),
        pending: None,
        text,
    };
    let value = visitor.visit_map(&mut entries)?;
    if entries.fields.len() == 0 {
        Ok(value)
    } else {
        Err(de::Error::invalid_length(length, &"fewer fields"))
    }
}

/// The elements of an array, for a sequence visitor.
struct Elements {
    /// What is left.
    items: vec::IntoIter<Value>,
    /// The position of the next element.
    index: usize,
    /// See [`Decoder::text`].
    text: bool,
}

impl<'de> SeqAccess<'de> for &mut Elements {
    type Error = DecodeError;

    /// Decodes the next element; an error gets its position.
    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, DecodeError> {
        let Some(value) = self.items.next() else {
            return Ok(None);
        };
        let index = self.index;
        self.index += 1;
        let decoder = Decoder {
            value,
            text: self.text,
        };
        seed.deserialize(decoder)
            .map(Some)
            .map_err(|error| error.at(Segment::Index(index)))
    }

    /// Returns how many elements are left.
    fn size_hint(&self) -> Option<usize> {
        Some(self.items.len())
    }
}

/// The fields of an object, for a map visitor.
struct Entries {
    /// What is left.
    fields: serde_json::map::IntoIter,
    /// The key and value of the entry whose key was read.
    pending: Option<(String, Value)>,
    /// See [`Decoder::text`].
    text: bool,
}

impl<'de> MapAccess<'de> for &mut Entries {
    type Error = DecodeError;

    /// Decodes the next key. A key is text, so a number or boolean key is parsed.
    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, DecodeError> {
        let Some((key, value)) = self.fields.next() else {
            return Ok(None);
        };
        let decoder = Decoder {
            value: Value::String(key.clone()),
            text: true,
        };
        self.pending = Some((key, value));
        seed.deserialize(decoder).map(Some)
    }

    /// Decodes the value of the key read last; an error gets the key.
    fn next_value_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<T::Value, DecodeError> {
        let Some((key, value)) = self.pending.take() else {
            return Err(de::Error::custom("a value without a key"));
        };
        let decoder = Decoder {
            value,
            text: self.text,
        };
        seed.deserialize(decoder)
            .map_err(|error| error.at(Segment::Key(key)))
    }

    /// Returns how many entries are left.
    fn size_hint(&self) -> Option<usize> {
        Some(self.fields.len())
    }
}

/// A variant of an enum with the content it came with, if any.
struct Variant {
    /// The name of the variant.
    name: String,
    /// The content: none for a plain string.
    value: Option<Value>,
    /// See [`Decoder::text`].
    text: bool,
}

impl<'de> EnumAccess<'de> for Variant {
    type Error = DecodeError;
    type Variant = Self;

    /// Decodes the name of the variant.
    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self), DecodeError> {
        let name = Decoder {
            value: Value::String(self.name.clone()),
            text: true,
        };
        Ok((seed.deserialize(name)?, self))
    }
}

impl<'de> VariantAccess<'de> for Variant {
    type Error = DecodeError;

    /// Accepts no content, or null.
    fn unit_variant(self) -> Result<(), DecodeError> {
        match self.value {
            None => Ok(()),
            Some(value) => <()>::deserialize(Decoder {
                value,
                text: self.text,
            }),
        }
    }

    /// Decodes the content.
    fn newtype_variant_seed<T: DeserializeSeed<'de>>(
        self,
        seed: T,
    ) -> Result<T::Value, DecodeError> {
        match self.value {
            Some(value) => seed.deserialize(Decoder {
                value,
                text: self.text,
            }),
            None => Err(de::Error::invalid_type(
                Unexpected::UnitVariant,
                &"a newtype variant",
            )),
        }
    }

    /// Decodes the content as a sequence.
    fn tuple_variant<V: Visitor<'de>>(
        self,
        _length: usize,
        visitor: V,
    ) -> Result<V::Value, DecodeError> {
        match self.value {
            Some(value) => Decoder {
                value,
                text: self.text,
            }
            .deserialize_seq(visitor),
            None => Err(de::Error::invalid_type(
                Unexpected::UnitVariant,
                &"a tuple variant",
            )),
        }
    }

    /// Decodes the content as an object.
    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, DecodeError> {
        match self.value {
            Some(value) => Decoder {
                value,
                text: self.text,
            }
            .deserialize_struct("", fields, visitor),
            None => Err(de::Error::invalid_type(
                Unexpected::UnitVariant,
                &"a struct variant",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use serde::Deserialize;
    use serde_json::json;

    use super::*;

    /// A struct with a list of structs.
    #[derive(Debug, Deserialize, PartialEq)]
    struct Order {
        /// Who orders.
        customer: String,
        /// What is ordered.
        items: Vec<Item>,
    }

    /// One line of an order.
    #[derive(Debug, Deserialize, PartialEq)]
    struct Item {
        /// Which product.
        product: u32,
        /// How many.
        quantity: i64,
    }

    /// An enum of every shape.
    #[derive(Debug, Deserialize, PartialEq)]
    enum Shape {
        /// No content.
        Dot,
        /// One value.
        Circle(f64),
        /// Two values.
        Line(i32, i32),
        /// Named fields.
        Rect {
            /// Width.
            w: u32,
            /// Height.
            h: u32,
        },
    }

    /// A type with a flattened map and renamed fields.
    #[derive(Debug, Deserialize, PartialEq)]
    struct Flat {
        /// A plain field.
        id: u32,
        /// Everything else.
        #[serde(flatten)]
        rest: HashMap<String, Value>,
    }

    /// Either of two shapes of value.
    #[derive(Debug, Deserialize, PartialEq)]
    #[serde(untagged)]
    enum Either {
        /// A number.
        Number(u32),
        /// A text.
        Text(String),
    }

    /// A wrapper around one value.
    #[derive(Debug, Deserialize, PartialEq)]
    struct Id(u32);

    /// A tuple struct.
    #[derive(Debug, Deserialize, PartialEq)]
    struct Pair(u8, String);

    /// Decodes JSON-like values and returns the error text on failure.
    fn json_decode<T: DeserializeOwned>(value: Value) -> Result<T, String> {
        decode(value, false, None)
    }

    /// Decodes text values.
    fn text_decode<T: DeserializeOwned>(value: Value, name: Option<&str>) -> Result<T, String> {
        decode(value, true, name)
    }

    /// Values that serde_json reads keep their meaning.
    #[test]
    fn the_usual_shapes_work() {
        let order: Order =
            json_decode(json!({"customer": "a", "items": [{"product": 1, "quantity": 2}]}))
                .unwrap();
        assert_eq!(
            order.items[0],
            Item {
                product: 1,
                quantity: 2
            }
        );
        assert_eq!(json_decode::<Option<u32>>(json!(null)).unwrap(), None);
        assert_eq!(json_decode::<Option<u32>>(json!(3)).unwrap(), Some(3));
        assert_eq!(json_decode::<Id>(json!(7)).unwrap(), Id(7));
        assert_eq!(
            json_decode::<Pair>(json!([1, "x"])).unwrap(),
            Pair(1, "x".into())
        );
        assert_eq!(
            json_decode::<(u8, bool)>(json!([1, true])).unwrap(),
            (1, true)
        );
        assert_eq!(
            json_decode::<Vec<f32>>(json!([1, 2.5])).unwrap(),
            [1.0, 2.5]
        );
        assert_eq!(json_decode::<()>(json!(null)).unwrap(), ());
        assert_eq!(
            json_decode::<Either>(json!("x")).unwrap(),
            Either::Text("x".into())
        );
        assert_eq!(json_decode::<Either>(json!(4)).unwrap(), Either::Number(4));
        let map: HashMap<u32, String> = json_decode(json!({"1": "a", "20": "b"})).unwrap();
        assert_eq!(map[&20], "b");
        let flat: Flat = json_decode(json!({"id": 1, "a": [1, 2], "b": {"c": null}})).unwrap();
        assert_eq!((flat.id, flat.rest.len()), (1, 2));
    }

    /// Every shape of enum is read from its JSON form.
    #[test]
    fn enums_are_read() {
        assert_eq!(json_decode::<Shape>(json!("Dot")).unwrap(), Shape::Dot);
        assert_eq!(
            json_decode::<Shape>(json!({"Circle": 1.5})).unwrap(),
            Shape::Circle(1.5)
        );
        assert_eq!(
            json_decode::<Shape>(json!({"Line": [1, 2]})).unwrap(),
            Shape::Line(1, 2)
        );
        let rect = json_decode::<Shape>(json!({"Rect": {"w": 1, "h": 2}})).unwrap();
        assert_eq!(rect, Shape::Rect { w: 1, h: 2 });
        assert!(json_decode::<Shape>(json!({"Rect": [1, 2]})).is_err());
        assert!(json_decode::<Shape>(json!({"Dot": 1, "Circle": 2})).is_err());
        assert!(json_decode::<Shape>(json!("Nope")).is_err());
    }

    /// A struct is refused when the value is an array, at every depth (F1).
    #[test]
    fn a_struct_is_never_read_from_an_array() {
        let error = json_decode::<Item>(json!([1, 2])).unwrap_err();
        assert_eq!(error, "expected an object");
        let error = json_decode::<Order>(json!({"customer": "a", "items": [[1, 2]]})).unwrap_err();
        assert_eq!(error, "items[0]: expected an object");
        assert!(json_decode::<Vec<Item>>(json!([[1, 2]])).is_err());
    }

    /// An error starts with the path of the field (F5), and only the first mistake is reported.
    #[test]
    fn errors_start_with_the_path() {
        let value = json!({"customer": "a", "items": [
            {"product": 1, "quantity": 2},
            {"product": 2, "quantity": 3},
            {"product": 3, "quantity": 4},
            {"product": 4, "quantity": "2"},
        ]});
        let error = json_decode::<Order>(value).unwrap_err();
        assert_eq!(
            error,
            r#"items[3].quantity: invalid type: string "2", expected i64"#
        );
        let error = json_decode::<Order>(json!({"customer": "a", "items": [{"product": 1}]}));
        assert_eq!(error.unwrap_err(), "items[0]: missing field `quantity`");
        let error = json_decode::<Order>(json!({"customer": 5, "items": 1})).unwrap_err();
        assert!(
            error.starts_with("customer: invalid type: integer `5`"),
            "{error}"
        );
        assert_eq!(
            text_decode::<u32>(json!("x"), Some("page")).unwrap_err(),
            "page: invalid digit found in string"
        );
    }

    /// Where serde buffers the value first, it reads the buffer itself: a struct inside an untagged enum can still
    /// come from an array. The rule of the decoder does not reach there.
    #[test]
    fn what_serde_buffers_is_not_checked() {
        /// A struct inside an untagged enum.
        #[derive(Debug, Deserialize, PartialEq)]
        #[serde(untagged)]
        enum Wrapped {
            /// The only choice.
            Item(Item),
        }
        assert_eq!(
            json_decode::<Wrapped>(json!([1, 2])).unwrap(),
            Wrapped::Item(Item {
                product: 1,
                quantity: 2
            })
        );
        assert!(json_decode::<Item>(json!([1, 2])).is_err());
    }

    /// A query string, read as a sequence of pairs, works too.
    #[test]
    fn a_map_is_a_sequence_of_pairs_in_text_mode() {
        let pairs: Vec<(String, String)> =
            text_decode(json!({"a": "1", "b": ["x", "y"]}), None).unwrap();
        let expected =
            [("a", "1"), ("b", "x"), ("b", "y")].map(|(k, v)| (k.to_owned(), v.to_owned()));
        assert_eq!(pairs, expected);
        assert!(json_decode::<Vec<(String, String)>>(json!({"a": "1"})).is_err());
    }

    /// Text mode converts strings on demand, as `serde_urlencoded` did, and nothing else changes.
    #[test]
    fn text_mode_converts_strings() {
        assert_eq!(text_decode::<u32>(json!("5"), Some("n")).unwrap(), 5);
        assert_eq!(text_decode::<i8>(json!("-5"), None).unwrap(), -5);
        assert_eq!(text_decode::<f64>(json!("2.5"), None).unwrap(), 2.5);
        assert!(text_decode::<bool>(json!("true"), None).unwrap());
        assert_eq!(text_decode::<String>(json!("5"), None).unwrap(), "5");
        assert_eq!(
            text_decode::<Option<u32>>(json!("5"), None).unwrap(),
            Some(5)
        );
        assert_eq!(text_decode::<Option<u32>>(json!(null), None).unwrap(), None);
        assert_eq!(
            text_decode::<Shape>(json!("Dot"), None).unwrap(),
            Shape::Dot
        );
        assert_eq!(text_decode::<Id>(json!("9"), None).unwrap(), Id(9));
        let all: HashMap<String, u32> = text_decode(json!({"a": "1", "b": "2"}), None).unwrap();
        assert_eq!(all["b"], 2);
        let numbered: HashMap<u8, bool> = text_decode(json!({"1": "true"}), None).unwrap();
        assert!(numbered[&1]);
        #[derive(Deserialize)]
        struct Query {
            /// A page.
            page: u32,
            /// A filter.
            filter: Option<String>,
        }
        let query: Query = text_decode(json!({"page": "3"}), None).unwrap();
        assert_eq!((query.page, query.filter), (3, None));
        let error = text_decode::<Query>(json!({"page": "x"}), None)
            .err()
            .unwrap();
        assert_eq!(error, "page: invalid digit found in string");
        // The body does not convert.
        assert!(json_decode::<u32>(json!("5")).is_err());
    }
}
