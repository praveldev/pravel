//! `#[interface]`: plain data that is written to JSON and read from it.

// Clippy allows `unwrap` in test functions only, and this file has helpers.
#![allow(clippy::unwrap_used)]
#![deny(warnings)]

use pravel::{prelude::*, serde_json};

/// Writes a value.
fn write(value: impl pravel::serde::Serialize) -> Value {
    serde_json::to_value(value).unwrap()
}

/// Asserts that `value` is written as `json`, and that `json` is read as `value`.
#[track_caller]
fn round_trip<T>(value: &T, json: Value)
where
    T: pravel::serde::Serialize + pravel::serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    assert_eq!(write(value), json);
    assert_eq!(&serde_json::from_value::<T>(json).unwrap(), value);
}

/// What a token holds.
#[interface]
#[derive(Debug, PartialEq)]
struct JwtPayload {
    sub: String,
    roles: Vec<Role>,
}

/// The roles.
#[interface(lowercase)]
#[derive(Debug, PartialEq)]
enum Role {
    Admin,
    #[expose(name = "client")]
    Customer,
}

/// Identifier of a job.
#[interface]
#[derive(Debug, PartialEq)]
struct JobId(u64);

/// Nothing.
#[interface]
#[derive(Debug, PartialEq)]
struct Ping;

/// A message with data.
#[interface(snake_case)]
#[derive(Debug, PartialEq)]
enum Event {
    OrderCreated { id: u64 },
    Moved(u8, u8),
    Closed,
}

/// A page of something.
#[interface(camel_case)]
#[derive(Debug, PartialEq)]
struct Paged<T: Clone> {
    all_items: Vec<T>,
}

/// IF1: every shape of a struct and of an enum, also with a type parameter.
#[test]
fn shapes() {
    let payload = JwtPayload {
        sub: "1".into(),
        roles: vec![Role::Admin, Role::Customer],
    };
    round_trip(
        &payload,
        json!({ "sub": "1", "roles": ["admin", "client"] }),
    );
    round_trip(&JobId(7), json!(7));
    round_trip(&Ping, json!(null));
    round_trip(
        &Event::OrderCreated { id: 1 },
        json!({ "order_created": { "id": 1 } }),
    );
    round_trip(&Event::Moved(1, 2), json!({ "moved": [1, 2] }));
    round_trip(&Event::Closed, json!("closed"));
    round_trip(&Paged { all_items: vec![1] }, json!({ "allItems": [1] }));
}

/// IF1: an answer may borrow.
#[test]
fn borrowed_answer() {
    /// Shows a name.
    #[interface(response)]
    struct Shown<'a> {
        name: &'a str,
    }
    let name = String::from("a");
    assert_eq!(write(Shown { name: &name }), json!({ "name": "a" }));
}

/// IF5: an excluded field needs no `Serialize`.
#[test]
fn excluded_field() {
    /// A type without any trait.
    struct Hash;

    /// A user, as the API shows it.
    #[interface(response)]
    struct UserEntity {
        #[expose(name = "firstName")]
        first_name: String,
        #[exclude]
        #[allow(dead_code)]
        password: Hash,
    }
    let user = UserEntity {
        first_name: "Ada".into(),
        password: Hash,
    };
    assert_eq!(write(user), json!({ "firstName": "Ada" }));
}

/// IF5, IF6: what has an excluded field can be read back with `#[default]` only.
#[test]
fn excluded_field_that_is_read() {
    /// Can be read back.
    #[interface]
    #[derive(Debug, PartialEq)]
    struct Session {
        id: u8,
        #[exclude]
        #[default]
        secret: String,
    }
    let session = serde_json::from_value::<Session>(json!({ "id": 1, "secret": "x" })).unwrap();
    assert_eq!(session.secret, "x");
    let written = write(&session);
    assert_eq!(written, json!({ "id": 1 }));
    assert_eq!(
        serde_json::from_value::<Session>(written).unwrap().secret,
        ""
    );

    /// Cannot.
    #[interface]
    #[derive(Debug)]
    #[allow(dead_code)]
    struct Login {
        #[exclude]
        password: String,
    }
    assert!(serde_json::from_value::<Login>(json!({})).is_err());
}

/// The default of a text, for one that is not a literal.
const COLOUR: &str = "black";

/// IF6, IF7, IF8: values of several types, in an enum and in a generic type too; names win over the case; other
/// attributes of serde stay.
#[test]
fn defaults_and_names() {
    /// Which part of a list to return.
    #[interface(camel_case, forbid_non_whitelisted)]
    #[derive(Debug, PartialEq)]
    struct Page<T: From<u8>> {
        #[default(20)]
        #[serde(alias = "size")]
        max_items: i64,
        #[default("new")]
        sort_by: String,
        #[default(COLOUR.to_owned())]
        #[expose(name = "color")]
        line_color: String,
        #[default(None)]
        after: Option<String>,
        #[default(T::from(1))]
        first: T,
    }
    let page: Page<u16> = serde_json::from_value(json!({})).unwrap();
    let written =
        json!({ "maxItems": 20, "sortBy": "new", "color": "black", "after": null, "first": 1 });
    round_trip(&page, written);
    let page: Page<u16> = serde_json::from_value(json!({ "size": 5 })).unwrap();
    assert_eq!(page.max_items, 5);
    assert!(serde_json::from_value::<Page<u16>>(json!({ "limit": 5 })).is_err());

    /// Data in cases.
    #[interface]
    #[derive(Debug, PartialEq)]
    enum Command {
        Wait {
            #[default(3)]
            seconds: u8,
        },
        Stop {
            #[default(9)]
            seconds: u8,
        },
    }
    let command: Command = serde_json::from_value(json!({ "Stop": {} })).unwrap();
    assert_eq!(command, Command::Stop { seconds: 9 });
    let command: Command = serde_json::from_value(json!({ "Wait": {} })).unwrap();
    assert_eq!(command, Command::Wait { seconds: 3 });
}

/// `#[flatten]` puts the fields of one type into another (`IntersectionType`).
#[test]
fn flattened_field() {
    /// The inner fields.
    #[interface]
    #[derive(Debug, PartialEq)]
    struct Order {
        id: u8,
    }

    /// The outer fields.
    #[interface]
    #[derive(Debug, PartialEq)]
    struct OrderDetails {
        #[flatten]
        order: Order,
        total: u8,
    }
    let details = OrderDetails {
        order: Order { id: 1 },
        total: 2,
    };
    round_trip(&details, json!({ "id": 1, "total": 2 }));
}

/// A field under a `#[cfg]` has its default under it too, and `#[default]` on a variant stays that of Rust.
#[test]
fn conditions_and_variants() {
    /// Has the same field twice, one of them for no system.
    #[interface(request)]
    struct Limits {
        #[cfg(any())]
        #[default(Missing)]
        max: Missing,
        #[cfg(not(any()))]
        #[default(7)]
        max: u8,
    }
    assert_eq!(serde_json::from_value::<Limits>(json!({})).unwrap().max, 7);

    /// Has a variant that is the default.
    #[interface]
    #[derive(Debug, Default, PartialEq)]
    enum State {
        #[default]
        #[expose(name = "o")]
        Open,
        Closed,
    }
    round_trip(&State::default(), json!("o"));
    round_trip(&State::Closed, json!("Closed"));
}

/// Writes a type with the macro.
macro_rules! data {
    ($name:ident { $field:ident: $ty:ty = $value:expr }) => {
        #[interface]
        struct $name {
            #[default($value)]
            $field: $ty,
        }
    };
}

data!(Written { size: u32 = 4 });

/// IF-P1: a type that a macro of the application writes.
#[test]
fn type_from_a_macro() {
    let written: Written = serde_json::from_value(json!({})).unwrap();
    assert_eq!(written.size, 4);
}

/// IF10: an import by name wins over the prelude.
mod own_import {
    use pravel::prelude::*;
    use serde_json::json;

    /// Writes a value.
    #[test]
    fn value() {
        let value: Value = json!([1]);
        assert_eq!(value, pravel::json!([1]));
    }
}

/// Another crate with derives that are called like those of serde.
mod rkyv {
    pub use std::{fmt::Debug as Serialize, hash::Hash as Deserialize};
}

/// Has the derives of that crate, and those of serde from the macro.
#[interface(camel_case)]
#[derive(rkyv::Serialize, rkyv::Deserialize, PartialEq)]
struct Archived {
    #[default(3)]
    page_size: u8,
}

/// Has its own derives of serde, by a path.
#[interface(camel_case)]
#[derive(Debug, PartialEq, pravel::serde::Serialize, ::pravel::serde::Deserialize)]
struct Derived {
    page_size: u8,
}

/// A `Serialize` of another crate does not replace that of serde.
#[test]
fn derives_of_other_crates() {
    round_trip(&Archived { page_size: 1 }, json!({ "pageSize": 1 }));
    let archived: Archived = serde_json::from_value(json!({})).unwrap();
    assert_eq!(archived, Archived { page_size: 3 });
    round_trip(&Derived { page_size: 1 }, json!({ "pageSize": 1 }));
}
