//! Built-in pipes.

use std::{borrow::Cow, marker::PhantomData};

use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{
    ArgumentMetadata, BadRequestException, ParamType, PipeTransform, Result, decode::decode,
    direct::decode_json,
};

/// Converts an integer string or number into `i64` (`ParseIntPipe`).
#[derive(Debug, Clone, Copy, Default)]
pub struct ParseIntPipe;

impl PipeTransform for ParseIntPipe {
    type Output = i64;

    /// Accepts strings matching `^-?\d+$` and whole numbers. Fails with 400 otherwise and on overflow.
    async fn transform(&self, value: Value, _metadata: &ArgumentMetadata) -> Result<i64> {
        let parsed = match &value {
            // `i64::from_str` accepts a leading `+`, which NestJS rejects.
            Value::String(text) if !text.starts_with('+') => text.parse().ok(),
            Value::Number(number) => number.as_i64().or_else(|| whole_float(number.as_f64()?)),
            _ => None,
        };
        parsed.ok_or_else(|| {
            BadRequestException::new("Validation failed (numeric string is expected)").into()
        })
    }
}

/// Converts a float without a fraction, such as `5.0`, which JavaScript does not distinguish from `5`.
/// Returns `None` beyond the range where every integer is exact.
fn whole_float(number: f64) -> Option<i64> {
    const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
    (number.fract() == 0.0 && number.abs() <= MAX_SAFE_INTEGER).then_some(number as i64)
}

/// Converts `true`, `false` and their string forms into `bool` (`ParseBoolPipe`).
#[derive(Debug, Clone, Copy, Default)]
pub struct ParseBoolPipe;

impl PipeTransform for ParseBoolPipe {
    type Output = bool;

    /// Fails with 400 for anything but the two booleans and the strings `"true"` and `"false"`.
    async fn transform(&self, value: Value, _metadata: &ArgumentMetadata) -> Result<bool> {
        match &value {
            Value::Bool(flag) => Ok(*flag),
            Value::String(text) if text == "true" => Ok(true),
            Value::String(text) if text == "false" => Ok(false),
            _ => Err(
                BadRequestException::new("Validation failed (boolean string is expected)").into(),
            ),
        }
    }
}

/// Deserializes an argument into `T`. Plays the part of the DTO type and `transform: true` of `ValidationPipe`.
///
/// Body values are read as JSON. Query, path and header values are text, so `"5"` can become a number.
/// A struct is never built from an array, except inside what serde buffers itself (untagged and tagged enums,
/// `#[serde(flatten)]`). The 400 message starts with the path of the field, as in
/// `items[3].quantity: invalid type: string "2", expected i64`, or with the name of a named parameter.
pub struct DeserializePipe<T> {
    marker: PhantomData<fn() -> T>,
}

impl<T> DeserializePipe<T> {
    /// Creates the pipe.
    pub fn new() -> Self {
        Self {
            marker: PhantomData,
        }
    }
}

impl<T> Default for DeserializePipe<T> {
    /// Creates the pipe.
    fn default() -> Self {
        Self::new()
    }
}

impl<T: DeserializeOwned + Send + 'static> PipeTransform for DeserializePipe<T> {
    type Output = T;

    /// Fails with 400 when the value does not fit `T`. The message starts with the path of the field.
    async fn transform(&self, value: Value, metadata: &ArgumentMetadata) -> Result<T> {
        let text = !matches!(metadata.kind, ParamType::Body | ParamType::Custom);
        decode(value, text, metadata.data.as_deref())
            .map_err(|message| BadRequestException::new(message).into())
    }

    /// Returns the value only when `transform` would give the same one.
    fn decode_body(&self, body: &[u8]) -> Option<Result<T>> {
        decode_json(body).map(Ok)
    }
}

/// Replaces a missing value with a default (`DefaultValuePipe`). Put it before a parsing pipe:
/// `#[query("page", DefaultValuePipe::new(1), ParseIntPipe)]`.
#[derive(Debug, Clone)]
pub struct DefaultValuePipe {
    default: Value,
}

impl DefaultValuePipe {
    /// Creates the pipe. The default is converted to JSON once, here. Fails to compile for a type without
    /// `Serialize`. A default that cannot be serialized (a map with non-string keys) becomes `null`, and a warning
    /// is logged.
    pub fn new<T: Serialize>(default: T) -> Self {
        let default = serde_json::to_value(default).unwrap_or_else(|error| {
            tracing::warn!("the default value of a `DefaultValuePipe` cannot be serialized, so it is null: {error}");
            Value::Null
        });
        Self { default }
    }
}

impl PipeTransform for DefaultValuePipe {
    type Output = Value;

    /// Returns a copy of the default when the value is `null`, the value otherwise. Never fails.
    async fn transform(&self, value: Value, _metadata: &ArgumentMetadata) -> Result<Value> {
        Ok(if value.is_null() {
            self.default.clone()
        } else {
            value
        })
    }

    /// Returns `true`: the pipe supplies a value.
    fn has_default(&self) -> bool {
        true
    }
}

/// Turns a list into an array (`ParseArrayPipe`): a string is split on the separator, an array is kept.
/// With [`ParseArrayPipe::items`] the elements are decoded into `T` and the output is `Vec<T>`.
///
/// Without `items` the type parameter is [`Value`] and the pipe maps a [`Value`] to a [`Value`], so it also works
/// as a route-level pipe.
#[derive(Debug, Clone)]
pub struct ParseArrayPipe<T = Value> {
    separator: Cow<'static, str>,
    optional: bool,
    items: PhantomData<fn() -> T>,
}

/// Marks a [`ParseArrayPipe`] whose elements are decoded into `T`. Made by [`ParseArrayPipe::items`]; it is a
/// separate type so that the pipe of raw values and the typed pipe do not overlap.
#[derive(Debug, Clone, Copy)]
pub struct ArrayItems<T>(PhantomData<fn() -> T>);

impl ParseArrayPipe<Value> {
    /// Creates the pipe with the separator `,`. Elements stay strings, or what the array held.
    pub fn new() -> Self {
        Self {
            separator: Cow::Borrowed(","),
            optional: false,
            items: PhantomData,
        }
    }

    /// Decodes each element into `T` (`items`). A string element is decoded as it is, and read as JSON only when that
    /// fails, so `"1"` becomes `1` for `T = i64` and stays `"1"` for `T = String`.
    pub fn items<T: DeserializeOwned + Send + 'static>(self) -> ParseArrayPipe<ArrayItems<T>> {
        ParseArrayPipe {
            separator: self.separator,
            optional: self.optional,
            items: PhantomData,
        }
    }
}

impl Default for ParseArrayPipe<Value> {
    /// Creates the pipe with the separator `,`.
    fn default() -> Self {
        Self::new()
    }
}

impl<T> ParseArrayPipe<T> {
    /// Changes the separator (`separator`).
    pub fn separator(self, separator: &'static str) -> Self {
        Self {
            separator: Cow::Borrowed(separator),
            ..self
        }
    }

    /// Lets a missing value through as `null`, or as an empty `Vec` for `items` (`optional`).
    pub fn optional(self) -> Self {
        Self {
            optional: true,
            ..self
        }
    }

    /// Turns the value into the elements of the array. Returns `None` for a missing value that is allowed.
    /// Fails with 400 for a missing value that is not allowed and for a value that is neither text nor an array.
    fn elements(&self, value: Value) -> Result<Option<Vec<Value>>> {
        match value {
            Value::Null if self.optional => Ok(None),
            Value::Array(elements) => Ok(Some(elements)),
            Value::String(text) => Ok(Some(
                text.trim()
                    .split(self.separator.as_ref())
                    .map(|part| Value::String(part.to_owned()))
                    .collect(),
            )),
            _ => {
                Err(BadRequestException::new("Validation failed (parsable array expected)").into())
            }
        }
    }
}

impl PipeTransform for ParseArrayPipe<Value> {
    type Output = Value;

    /// Returns the array. Fails with 400 when the value is missing (unless `optional`) or is not text or an array.
    async fn transform(&self, value: Value, _metadata: &ArgumentMetadata) -> Result<Value> {
        Ok(self.elements(value)?.map_or(Value::Null, Value::Array))
    }

    /// Returns `optional`: a missing value is let through.
    fn has_default(&self) -> bool {
        self.optional
    }
}

impl<T: DeserializeOwned + Send + 'static> PipeTransform for ParseArrayPipe<ArrayItems<T>> {
    type Output = Vec<T>;

    /// Returns the decoded elements. Fails with 400 as the untyped pipe does, and when an element does not fit `T`:
    /// the first one stops, with a message that starts with its index, as in `[2] invalid digit found in string`.
    async fn transform(&self, value: Value, metadata: &ArgumentMetadata) -> Result<Vec<T>> {
        let text = !matches!(metadata.kind, ParamType::Body | ParamType::Custom);
        let Some(elements) = self.elements(value)? else {
            return Ok(Vec::new());
        };
        elements
            .into_iter()
            .enumerate()
            .map(|(index, element)| {
                decode_element(element, text).map_err(|message| {
                    BadRequestException::new(format!("[{index}] {message}")).into()
                })
            })
            .collect()
    }

    /// Returns `optional`: a missing value is let through.
    fn has_default(&self) -> bool {
        self.optional
    }
}

/// Decodes one element as it is, in text mode for sources that hold text. Only when that fails and the element is a
/// string, the string is read as JSON and that is decoded. The error of the first attempt is the one reported.
/// So `T = String` keeps the text as it is, as `items: String` does in NestJS, and a string such as `{"a":1}` still
/// decodes into a struct.
fn decode_element<T: DeserializeOwned>(element: Value, text: bool) -> Result<T, String> {
    let json_text = match &element {
        Value::String(string) => Some(string.clone()),
        _ => None,
    };
    decode(element, text, None).or_else(|message| {
        json_text
            .and_then(|string| serde_json::from_str::<Value>(&string).ok())
            .and_then(|parsed| decode(parsed, false, None).ok())
            .ok_or(message)
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use serde_json::json;

    use super::*;
    use crate::test_util::run;

    /// Runs a pipe on a value read from `kind`.
    fn pipe<P: PipeTransform>(
        pipe: P,
        value: Value,
        kind: ParamType,
        data: Option<&'static str>,
    ) -> Result<P::Output> {
        let metadata = ArgumentMetadata {
            kind,
            data: data.map(Into::into),
        };
        run(pipe.transform(value, &metadata))
    }

    /// `ParseIntPipe` accepts exactly what the NestJS pipe accepts, minus values that overflow.
    #[test]
    fn parse_int() {
        let parse = |value| pipe(ParseIntPipe, value, ParamType::Param, Some("id"));
        for (value, expected) in [
            (json!("42"), 42),
            (json!("-7"), -7),
            (json!(5), 5),
            (json!(5.0), 5),
        ] {
            assert_eq!(parse(value).unwrap(), expected);
        }
        for value in [
            json!("3.14"),
            json!("+5"),
            json!("1e3"),
            json!("abc"),
            json!(""),
            json!("-"),
            json!(" 1"),
            json!("9223372036854775808"),
            json!(1.5),
            json!(1e300),
            json!(null),
            json!(true),
        ] {
            let error = parse(value.clone()).unwrap_err();
            assert_eq!(
                error.to_string(),
                "Validation failed (numeric string is expected)",
                "{value}"
            );
        }
    }

    /// `ParseBoolPipe` accepts only the two booleans and their exact string forms.
    #[test]
    fn parse_bool() {
        let parse = |value| pipe(ParseBoolPipe, value, ParamType::Query, Some("flag"));
        assert!(parse(json!("true")).unwrap() && parse(json!(true)).unwrap());
        assert!(!parse(json!("false")).unwrap() && !parse(json!(false)).unwrap());
        for value in [json!("TRUE"), json!("1"), json!(1), json!(null)] {
            let error = parse(value).unwrap_err();
            assert_eq!(
                error.to_string(),
                "Validation failed (boolean string is expected)"
            );
        }
    }

    /// Text sources convert strings to the target type; the body does not.
    #[test]
    fn deserialize_by_source() {
        let query = ParamType::Query;
        let single = pipe(
            DeserializePipe::<u32>::new(),
            json!("5"),
            query,
            Some("page"),
        );
        assert_eq!(single.unwrap(), 5);
        let all = pipe(
            DeserializePipe::<HashMap<String, u32>>::new(),
            json!({ "page": "2" }),
            query,
            None,
        );
        assert_eq!(all.unwrap()["page"], 2);
        let absent = pipe(
            DeserializePipe::<Option<u32>>::new(),
            json!(null),
            query,
            Some("page"),
        );
        assert_eq!(absent.unwrap(), None);
        let text = pipe(
            DeserializePipe::<String>::new(),
            json!("a&v=b"),
            ParamType::Param,
            Some("x"),
        );
        assert_eq!(text.unwrap(), "a&v=b");

        let body = ParamType::Body;
        assert_eq!(
            pipe(DeserializePipe::<u32>::new(), json!(5), body, None).unwrap(),
            5
        );
        assert!(pipe(DeserializePipe::<u32>::new(), json!("5"), body, None).is_err());
    }

    /// Unsupported shapes and conversion failures give 400.
    #[test]
    fn deserialize_failures() {
        for value in [
            json!("x"),
            json!(["1", "2"]),
            json!({ "a": 1 }),
            json!(null),
        ] {
            let error = pipe(
                DeserializePipe::<u32>::new(),
                value,
                ParamType::Query,
                Some("n"),
            );
            assert_eq!(error.unwrap_err().as_http().unwrap().get_status(), 400);
        }
    }

    /// The message of the error of a failed pipe, which must be a 400.
    fn bad_request<T>(result: Result<T>) -> String {
        let error = result.err().unwrap();
        assert_eq!(error.as_http().unwrap().get_status(), 400);
        error.to_string()
    }

    /// PP1-a: a missing value becomes the default, and a parsing pipe after it accepts that default.
    #[test]
    fn pp1_a_missing_value_becomes_the_default() {
        let default = DefaultValuePipe::new(1);
        let value = pipe(default, json!(null), ParamType::Query, Some("page")).unwrap();
        assert_eq!(value, json!(1));
        let page = pipe(ParseIntPipe, value, ParamType::Query, Some("page"));
        assert_eq!(page.unwrap(), 1);
    }

    /// PP1-b: values that are present pass, also the falsy ones.
    #[test]
    fn pp1_b_present_values_pass() {
        for (default, value) in [
            (json!(1), json!("0")),
            (json!(1), json!(0)),
            (json!(true), json!(false)),
            (json!(true), json!("false")),
            (json!("x"), json!("")),
            (json!([1]), json!([])),
        ] {
            let pipe_ = DefaultValuePipe::new(default);
            let passed = pipe(pipe_, value.clone(), ParamType::Query, Some("a")).unwrap();
            assert_eq!(passed, value);
        }
    }

    /// PP1-c: every call gets its own copy of the default.
    #[test]
    fn pp1_c_each_call_gets_a_copy() {
        let default = DefaultValuePipe::new(vec![1, 2]);
        let metadata = ArgumentMetadata::new(ParamType::Query, None);
        let mut first = run(default.transform(Value::Null, &metadata)).unwrap();
        if let Value::Array(items) = &mut first {
            items.push(json!(3));
        }
        assert_eq!(first, json!([1, 2, 3]));
        let second = run(default.transform(Value::Null, &metadata)).unwrap();
        assert_eq!(second, json!([1, 2]));
    }

    /// A default that cannot be serialized becomes `null` instead of failing.
    #[test]
    fn unserializable_default_is_null() {
        let keys = HashMap::from([((1, 2), "a")]);
        let default = DefaultValuePipe::new(keys);
        let value = pipe(default, Value::Null, ParamType::Query, None).unwrap();
        assert_eq!(value, Value::Null);
    }

    /// PP2-a: a string is split on the comma.
    #[test]
    fn pp2_a_string_is_split() {
        let parts = pipe(
            ParseArrayPipe::new(),
            json!("a,b"),
            ParamType::Query,
            Some("ids"),
        );
        assert_eq!(parts.unwrap(), json!(["a", "b"]));
    }

    /// PP2-b: typed items come from a string and from a repeated key, which is already an array.
    #[test]
    fn pp2_b_items_are_decoded() {
        for value in [json!("1,2"), json!(["1", "2"])] {
            let typed = ParseArrayPipe::new().items::<i64>();
            let numbers = pipe(typed, value, ParamType::Query, Some("ids"));
            assert_eq!(numbers.unwrap(), vec![1, 2]);
        }
        let body = pipe(
            ParseArrayPipe::new().items::<i64>(),
            json!([1, 2]),
            ParamType::Body,
            None,
        );
        assert_eq!(body.unwrap(), vec![1, 2]);
    }

    /// PP2-c: with `String` items, text that looks like a number stays text.
    #[test]
    fn pp2_c_string_items_stay_text() {
        let typed = ParseArrayPipe::new().items::<String>();
        let texts = pipe(typed, json!("1,x"), ParamType::Query, Some("ids"));
        assert_eq!(texts.unwrap(), ["1", "x"]);
    }

    /// PP2-d: the first element that does not fit stops the pipe, and its index leads the message.
    #[test]
    fn pp2_d_the_failing_index_is_reported() {
        let typed = ParseArrayPipe::new().items::<i64>();
        let failed = pipe(typed, json!("1,x,3"), ParamType::Query, Some("ids"));
        assert_eq!(bad_request(failed), "[1] invalid digit found in string");
    }

    /// PP2-e: a missing value is refused, unless the pipe is optional.
    #[test]
    fn pp2_e_missing_value() {
        let missing = pipe(ParseArrayPipe::new(), json!(null), ParamType::Query, None);
        assert_eq!(
            bad_request(missing),
            "Validation failed (parsable array expected)"
        );
        let typed = ParseArrayPipe::new().items::<i64>();
        let missing = pipe(typed, json!(null), ParamType::Query, None);
        assert_eq!(
            bad_request(missing),
            "Validation failed (parsable array expected)"
        );
        let optional = pipe(
            ParseArrayPipe::new().optional(),
            json!(null),
            ParamType::Query,
            None,
        );
        assert_eq!(optional.unwrap(), json!(null));
        let typed = ParseArrayPipe::new().items::<i64>().optional();
        let empty = pipe(typed, json!(null), ParamType::Query, None);
        assert!(empty.unwrap().is_empty());
    }

    /// PP2-f: the separator can be changed.
    #[test]
    fn pp2_f_separator() {
        let by = |text| {
            let semicolon = ParseArrayPipe::new().separator(";");
            pipe(semicolon, json!(text), ParamType::Query, None).unwrap()
        };
        assert_eq!(by("a;b"), json!(["a", "b"]));
        assert_eq!(by("a,b"), json!(["a,b"]));
    }

    /// PP2-g: a number, a boolean or an object is not a list.
    #[test]
    fn pp2_g_other_values_are_refused() {
        for value in [json!(5), json!(true), json!({ "a": 1 })] {
            let refused = pipe(ParseArrayPipe::new(), value, ParamType::Body, Some("ids"));
            assert_eq!(
                bad_request(refused),
                "Validation failed (parsable array expected)"
            );
        }
    }

    /// PP2-h: the whole string is trimmed, its parts are not.
    #[test]
    fn pp2_h_only_the_whole_string_is_trimmed() {
        let parts = pipe(
            ParseArrayPipe::new(),
            json!(" a, b "),
            ParamType::Query,
            None,
        );
        assert_eq!(parts.unwrap(), json!(["a", " b"]));
    }

    /// An element given as JSON text is read as JSON when decoding it as it is fails.
    #[test]
    fn items_may_be_json_text() {
        #[derive(Debug, PartialEq, serde::Deserialize)]
        struct Point {
            x: i64,
        }
        let typed = ParseArrayPipe::new().items::<Vec<u8>>();
        let nested = pipe(typed, json!(["[1,2]", "[]"]), ParamType::Query, None);
        assert_eq!(nested.unwrap(), vec![vec![1, 2], vec![]]);
        for kind in [ParamType::Query, ParamType::Body] {
            let typed = ParseArrayPipe::new().items::<Point>();
            let points = pipe(typed, json!(["{\"x\":1}"]), kind, None);
            assert_eq!(points.unwrap(), vec![Point { x: 1 }]);
        }
        let typed = ParseArrayPipe::new().items::<i64>();
        let body = pipe(typed, json!(["1", 2]), ParamType::Body, None);
        assert_eq!(body.unwrap(), vec![1, 2]);
    }

    /// With `String` items an element that is JSON text keeps its quotes, as `items: String` does in NestJS.
    #[test]
    fn quoted_string_items_keep_their_quotes() {
        for kind in [ParamType::Query, ParamType::Body] {
            let typed = ParseArrayPipe::new().items::<String>();
            let texts = pipe(typed, json!(["\"a\"", "1", "null"]), kind, None);
            assert_eq!(texts.unwrap(), ["\"a\"", "1", "null"]);
        }
    }

    /// PP3: the default applies to every kind of argument that holds `null`.
    #[test]
    fn pp3_every_kind_gets_the_default() {
        for kind in [
            ParamType::Body,
            ParamType::Query,
            ParamType::Param,
            ParamType::Header,
            ParamType::Custom,
        ] {
            let default = DefaultValuePipe::new("d");
            assert_eq!(pipe(default, Value::Null, kind, None).unwrap(), json!("d"));
        }
    }
}
