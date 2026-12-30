//! Validation of a decoded value by its type (`ValidationPipe` of `@nestjs/common`, without the decorators).

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    fmt::Display,
    hash::BuildHasher,
    marker::PhantomData,
    sync::Arc,
};

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::{
    ArgumentMetadata, BadRequestException, DeserializePipe, PipeTransform, Result,
    direct::decode_json,
};

/// Rules that a decoded value must keep. A macro that decodes a parameter by its type calls it when the type has
/// it (PV-R7); nothing derives it from attributes yet.
pub trait Validate {
    /// Returns one message for each broken rule, and none when the value is valid.
    fn validate(&self) -> Vec<String>;
}

impl<T: Validate> Validate for Option<T> {
    /// Validates the value when there is one.
    fn validate(&self) -> Vec<String> {
        self.as_ref().map(Validate::validate).unwrap_or_default()
    }
}

impl<T: Validate> Validate for Vec<T> {
    /// Validates each item and puts `[index] ` in front of its messages, as `ParseArrayPipe` of NestJS does.
    fn validate(&self) -> Vec<String> {
        self.as_slice().validate()
    }
}

impl<T: Validate> Validate for [T] {
    /// Validates each item and puts `[index] ` in front of its messages, as for a `Vec`.
    fn validate(&self) -> Vec<String> {
        keyed(self.iter().enumerate())
    }
}

impl<T: Validate, const N: usize> Validate for [T; N] {
    /// Validates each item and puts `[index] ` in front of its messages, as for a `Vec`.
    fn validate(&self) -> Vec<String> {
        keyed(self.iter().enumerate())
    }
}

impl<T: Validate> Validate for VecDeque<T> {
    /// Validates each item and puts `[index] ` in front of its messages, as for a `Vec`.
    fn validate(&self) -> Vec<String> {
        keyed(self.iter().enumerate())
    }
}

impl<T: Validate> Validate for BTreeSet<T> {
    /// Validates each item and puts `[index] ` in front of its messages; the index is the place in the order of
    /// the set.
    fn validate(&self) -> Vec<String> {
        keyed(self.iter().enumerate())
    }
}

impl<T: Validate, S: BuildHasher> Validate for HashSet<T, S> {
    /// Validates each item. The messages have no prefix, since an item of this set has no index or key; they are
    /// sorted so that the order does not depend on the hasher.
    fn validate(&self) -> Vec<String> {
        let mut messages: Vec<String> = self.iter().flat_map(Validate::validate).collect();
        messages.sort();
        messages
    }
}

impl<T: Validate + ?Sized> Validate for Box<T> {
    /// Validates the boxed value.
    fn validate(&self) -> Vec<String> {
        (**self).validate()
    }
}

impl<T: Validate + ?Sized> Validate for Arc<T> {
    /// Validates the shared value.
    fn validate(&self) -> Vec<String> {
        (**self).validate()
    }
}

/// Puts `[key] ` in front of the messages of each entry; for a list the key is the index.
fn keyed<'a, K: Display, V: Validate + 'a>(
    entries: impl Iterator<Item = (K, &'a V)>,
) -> Vec<String> {
    entries
        .flat_map(|(key, value)| {
            let messages = value.validate();
            messages
                .into_iter()
                .map(move |message| format!("[{key}] {message}"))
        })
        .collect()
}

impl<K: Display, V: Validate> Validate for BTreeMap<K, V> {
    /// Validates each value, in the order of the keys, and puts `[key] ` in front of its messages.
    fn validate(&self) -> Vec<String> {
        keyed(self.iter())
    }
}

impl<K: Display, V: Validate, S: BuildHasher> Validate for HashMap<K, V, S> {
    /// Validates each value and puts `[key] ` in front of its messages. The messages of different keys are sorted
    /// so that the order does not depend on the hasher.
    fn validate(&self) -> Vec<String> {
        let mut messages = keyed(self.iter());
        messages.sort();
        messages
    }
}

/// Fails with 400 and the body of NestJS, `{"statusCode": 400, "message": [..], "error": "Bad Request"}`, when
/// `value` breaks a rule. The one place where that body is made.
pub fn ensure_valid<T: Validate>(value: &T) -> Result<()> {
    let messages = value.validate();
    if messages.is_empty() {
        return Ok(());
    }
    let body = json!({ "statusCode": 400, "message": messages, "error": "Bad Request" });
    Err(BadRequestException::from_body(body).into())
}

/// Decodes an argument into `T` as [`DeserializePipe`] does, and then validates it (`ValidationPipe`). By hand:
/// `body().pipe(ValidationPipe::<CreateOrderDto>::new())`.
pub struct ValidationPipe<T> {
    marker: PhantomData<fn() -> T>,
}

impl<T> ValidationPipe<T> {
    /// Creates the pipe.
    pub fn new() -> Self {
        Self {
            marker: PhantomData,
        }
    }
}

impl<T> Default for ValidationPipe<T> {
    /// Creates the pipe.
    fn default() -> Self {
        Self::new()
    }
}

impl<T: DeserializeOwned + Validate + Send + 'static> PipeTransform for ValidationPipe<T> {
    type Output = T;

    /// Fails with the error of `DeserializePipe` when the value does not fit `T`, and with 400 and the messages of
    /// `T` when it breaks a rule.
    async fn transform(&self, value: Value, metadata: &ArgumentMetadata) -> Result<T> {
        let decoded: T = DeserializePipe::new().transform(value, metadata).await?;
        ensure_valid(&decoded)?;
        Ok(decoded)
    }

    /// Decodes and validates, once. `None` when the value cannot be decoded this way; nothing was validated then.
    fn decode_body(&self, body: &[u8]) -> Option<Result<T>> {
        let decoded: T = decode_json(body)?;
        Some(ensure_valid(&decoded).map(|()| decoded))
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;
    use crate::ParamType;

    /// A value with one rule: the name must not be empty.
    #[derive(Deserialize)]
    struct Order {
        name: String,
    }

    impl Validate for Order {
        /// Breaks the rule for an empty name.
        fn validate(&self) -> Vec<String> {
            if self.name.is_empty() {
                vec!["name should not be empty".to_owned()]
            } else {
                Vec::new()
            }
        }
    }

    /// Returns the body of the 400 that `result` carries.
    fn body_of<T>(result: Result<T>) -> Value {
        match result.err().as_ref().and_then(|error| error.as_http()) {
            Some(http) if http.get_status() == 400 => match http.get_response() {
                crate::ExceptionBody::Json(body) => body.clone(),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    }

    /// `Option` and `Vec` validate what they hold; the items of a `Vec` are numbered.
    #[test]
    fn option_and_vec_validate_their_items() {
        let empty = || Order {
            name: String::new(),
        };
        let fine = || Order {
            name: "a".to_owned(),
        };
        assert!(None::<Order>.validate().is_empty());
        assert_eq!(Some(empty()).validate(), ["name should not be empty"]);
        assert_eq!(
            vec![fine(), empty(), empty()].validate(),
            [
                "[1] name should not be empty",
                "[2] name should not be empty",
            ]
        );
        assert!(vec![fine()].validate().is_empty());
    }

    /// `Box`, `BTreeMap` and `HashMap` validate what they hold; the values of a map are keyed.
    #[test]
    fn boxes_and_maps_validate_their_values() {
        let empty = || Order {
            name: String::new(),
        };
        assert_eq!(Box::new(empty()).validate(), ["name should not be empty"]);
        let ordered = BTreeMap::from([("b", empty()), ("a", empty())]);
        assert_eq!(
            ordered.validate(),
            [
                "[a] name should not be empty",
                "[b] name should not be empty"
            ]
        );
        let hashed = HashMap::from([(2, empty()), (1, empty())]);
        assert_eq!(
            hashed.validate(),
            [
                "[1] name should not be empty",
                "[2] name should not be empty"
            ]
        );
        let none: BTreeMap<String, Order> = BTreeMap::new();
        assert!(none.validate().is_empty());
    }

    /// Returns an order that breaks the rule.
    fn unnamed() -> Order {
        Order {
            name: String::new(),
        }
    }

    /// `Arc` validates what it holds, also an unsized value.
    #[test]
    fn a_shared_value_is_validated() {
        assert_eq!(Arc::new(unnamed()).validate(), ["name should not be empty"]);
        let shared: Arc<dyn Validate> = Arc::new(unnamed());
        assert_eq!(shared.validate(), ["name should not be empty"]);
    }

    /// The items of an array and of a `VecDeque` are numbered from the front.
    #[test]
    fn arrays_and_deques_number_their_items() {
        let second = ["[1] name should not be empty"];
        let fine = || Order {
            name: "a".to_owned(),
        };
        assert_eq!([fine(), unnamed()].validate(), second);
        assert_eq!(VecDeque::from([fine(), unnamed()]).validate(), second);
        assert!([fine()].validate().is_empty());
    }

    /// An item of a set with a rule on its number, which gives the set its order.
    #[derive(PartialEq, Eq, PartialOrd, Ord, Hash)]
    struct Even(u8);

    impl Validate for Even {
        /// Breaks the rule for an odd number.
        fn validate(&self) -> Vec<String> {
            if self.0.is_multiple_of(2) {
                Vec::new()
            } else {
                vec![format!("{} should be even", self.0)]
            }
        }
    }

    /// A slice behind `Box` or `Arc` is validated, with its items numbered.
    #[test]
    fn a_boxed_or_shared_slice_numbers_its_items() {
        let second = ["[1] name should not be empty"];
        let fine = || Order {
            name: "a".to_owned(),
        };
        let boxed: Box<[Order]> = Box::new([fine(), unnamed()]);
        assert_eq!(boxed.validate(), second);
        let shared: Arc<[Order]> = Arc::from([fine(), unnamed()]);
        assert_eq!(shared.validate(), second);
    }

    /// The items of a `BTreeSet` are numbered in the order of the set.
    #[test]
    fn an_ordered_set_numbers_its_items() {
        assert_eq!(
            BTreeSet::from([Even(3), Even(2), Even(1)]).validate(),
            ["[0] 1 should be even", "[2] 3 should be even"]
        );
    }

    /// The messages of a `HashSet` have no prefix and are sorted.
    #[test]
    fn a_hashed_set_sorts_its_messages() {
        assert_eq!(
            HashSet::from([Even(5), Even(3), Even(2), Even(1)]).validate(),
            ["1 should be even", "3 should be even", "5 should be even"]
        );
    }

    /// A broken rule answers 400 with the body of NestJS; a valid value passes; a value that does not fit keeps the
    /// message of `DeserializePipe`.
    #[tokio::test]
    async fn the_pipe_decodes_then_validates() {
        let pipe = ValidationPipe::<Order>::new();
        let metadata = ArgumentMetadata::new(ParamType::Body, None);
        let order = pipe
            .transform(json!({ "name": "a" }), &metadata)
            .await
            .unwrap();
        assert_eq!(order.name, "a");
        let body = body_of(pipe.transform(json!({ "name": "" }), &metadata).await);
        assert_eq!(
            body,
            json!({ "statusCode": 400, "message": ["name should not be empty"], "error": "Bad Request" })
        );
        let plain = DeserializePipe::<Order>::new()
            .transform(json!({ "name": 1 }), &metadata)
            .await;
        let piped = pipe.transform(json!({ "name": 1 }), &metadata).await;
        assert_eq!(
            plain.err().map(|e| e.to_string()),
            piped.err().map(|e| e.to_string())
        );
    }
}
