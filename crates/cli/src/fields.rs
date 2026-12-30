//! The fields of a resource, as `generate resource` gets them: `name:type[:unique][:optional]`.

use crate::names::{Name, is_keyword};

/// A field of a resource, as `price:i64:unique` gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// The name, in snake case.
    pub name: String,
    /// The type.
    pub kind: FieldType,
    /// Whether two rows may not have the same value.
    pub is_unique: bool,
    /// Whether it may be missing.
    pub is_optional: bool,
}

/// A type that a field can have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldType {
    /// A short text.
    String,
    /// A text of any length.
    Text,
    /// A whole number of 32 bits.
    I32,
    /// A whole number of 64 bits.
    I64,
    /// A number with a fraction.
    F64,
    /// Yes or no.
    Bool,
    /// A day.
    Date,
    /// A moment in UTC.
    DateTime,
    /// A UUID.
    Uuid,
    /// An exact number with four places.
    Decimal,
    /// Any JSON.
    Json,
}

/// What the files and the messages say about one type.
pub struct TypeInfo {
    /// The word on the command line.
    pub word: &'static str,
    /// The type in Rust.
    pub rust: &'static str,
    /// The attribute of the field in the entity, when the type needs one.
    pub attribute: Option<&'static str>,
    /// The function of the migration that declares the column, without `_null` and `_uniq`.
    pub column: &'static str,
    /// What that function takes after the name of the column.
    pub column_arguments: &'static str,
    /// The value in the test, as `json!` writes it, or `None` for the name of the field as a text.
    pub sample: Option<&'static str>,
    /// A second value, which the test changes the field to.
    pub other: &'static str,
    /// Whether the field can be `:unique`.
    pub can_be_unique: bool,
    /// The feature of `schemars` that the type needs in an application with a document.
    pub schema_feature: Option<&'static str>,
}

impl FieldType {
    /// Every type, in the order in which messages list them.
    pub const ALL: [Self; 11] = [
        Self::String,
        Self::Text,
        Self::I32,
        Self::I64,
        Self::F64,
        Self::Bool,
        Self::Date,
        Self::DateTime,
        Self::Uuid,
        Self::Decimal,
        Self::Json,
    ];

    /// The table of the types (section 2.1 of the design): the one place that says what each one is.
    pub fn info(self) -> TypeInfo {
        let plain = |word, rust, column, sample, other| TypeInfo {
            word,
            rust,
            attribute: None,
            column,
            column_arguments: "",
            sample,
            other,
            can_be_unique: true,
            schema_feature: None,
        };
        match self {
            Self::String => plain("string", "String", "string", None, "\"changed\""),
            Self::Text => TypeInfo {
                attribute: Some("#[sea_orm(column_type = \"Text\")]"),
                can_be_unique: false,
                ..plain("text", "String", "text", None, "\"changed\"")
            },
            Self::I32 => plain("i32", "i32", "integer", Some("1"), "2"),
            Self::I64 => plain("i64", "i64", "big_integer", Some("1"), "2"),
            Self::F64 => TypeInfo {
                can_be_unique: false,
                ..plain("f64", "f64", "double", Some("1.5"), "2.5")
            },
            Self::Bool => TypeInfo {
                can_be_unique: false,
                ..plain("bool", "bool", "boolean", Some("true"), "false")
            },
            Self::Date => TypeInfo {
                schema_feature: Some("chrono04"),
                ..plain(
                    "date",
                    "ChronoDate",
                    "date",
                    Some("\"2026-01-31\""),
                    "\"2026-02-01\"",
                )
            },
            Self::DateTime => TypeInfo {
                schema_feature: Some("chrono04"),
                ..plain(
                    "datetime",
                    "ChronoDateTimeUtc",
                    "timestamp_with_time_zone",
                    Some("\"2026-01-31T12:00:00Z\""),
                    "\"2026-02-01T12:00:00Z\"",
                )
            },
            Self::Uuid => TypeInfo {
                schema_feature: Some("uuid1"),
                ..plain(
                    "uuid",
                    "Uuid",
                    "uuid",
                    Some("\"00000000-0000-4000-8000-000000000001\""),
                    "\"00000000-0000-4000-8000-000000000002\"",
                )
            },
            Self::Decimal => TypeInfo {
                column_arguments: ", 16, 4",
                can_be_unique: false,
                schema_feature: Some("rust_decimal1"),
                ..plain(
                    "decimal",
                    "Decimal",
                    "decimal_len",
                    Some("\"12.5\""),
                    "\"13.5\"",
                )
            },
            Self::Json => TypeInfo {
                can_be_unique: false,
                ..plain(
                    "json",
                    "Json",
                    "json",
                    Some("{ \"key\": \"value\" }"),
                    "{ \"key\": \"other\" }",
                )
            },
        }
    }

    /// Reads the word of a type, `boolean` too.
    fn parse(word: &str) -> Option<Self> {
        let word = if word == "boolean" { "bool" } else { word };
        Self::ALL.into_iter().find(|kind| kind.info().word == word)
    }
}

/// Reads the fields of a command. Fails with one text that names every wrong field.
pub fn parse(arguments: &[&str]) -> Result<Vec<Field>, String> {
    let mut fields: Vec<Field> = Vec::new();
    let mut columns: Vec<String> = Vec::new();
    let mut wrong = Vec::new();
    for argument in arguments {
        let read = read(argument).and_then(|(field, column)| {
            if columns.contains(&column) {
                return Err(format!(
                    "there is a field with the column `{column}` already"
                ));
            }
            columns.push(column);
            Ok(field)
        });
        match read {
            Ok(field) => fields.push(field),
            Err(reason) => wrong.push(format!("  `{argument}`: {reason}")),
        }
    }
    if wrong.is_empty() {
        return Ok(fields);
    }
    let count = match wrong.len() {
        1 => "1 field is".to_owned(),
        count => format!("{count} fields are"),
    };
    let types: Vec<&str> = FieldType::ALL.iter().map(|kind| kind.info().word).collect();
    Err(format!(
        "{count} wrong. Nothing was changed\n{}\nA field is `name:type`, with `:unique` or `:optional` behind it. \
         Types: {}",
        wrong.join("\n"),
        types.join(", ")
    ))
}

/// Reads one field, and returns it with the name of its column. Fails with what is wrong first.
fn read(argument: &str) -> Result<(Field, String), String> {
    let mut parts = argument.split(':');
    let text = parts.next().unwrap_or_default();
    if is_keyword(&text.to_ascii_lowercase()) {
        return Err(format!("`{text}` is a Rust keyword. Choose another name"));
    }
    let name = Name::parse(text).map_err(|_| {
        "write the name with letters, digits and `_`, starting with a letter, and not as a Rust keyword".to_owned()
    })?;
    let (snake, column) = (name.snake(), name.pascal());
    if column == "Id" {
        return Err("every resource has `id` already. Leave the field out".to_owned());
    }
    if snake != text {
        return Err(format!("write the name as `{snake}`"));
    }
    let Some(word) = parts.next().filter(|word| !word.is_empty()) else {
        return Err(format!(
            "it has no type. Write `{snake}:string`, or another type"
        ));
    };
    let Some(kind) = FieldType::parse(word) else {
        return Err(match word {
            "number" | "int" | "integer" | "float" => format!(
                "there is no type `{word}`. Use `i64` for whole numbers, `f64` or `decimal` for others"
            ),
            _ => format!("there is no type `{word}`"),
        });
    };
    let mut field = Field {
        name: snake,
        kind,
        is_unique: false,
        is_optional: false,
    };
    for modifier in parts {
        let (word, flag) = match modifier {
            "unique" => ("unique", &mut field.is_unique),
            "optional" | "nullable" => ("optional", &mut field.is_optional),
            _ => {
                return Err(format!(
                    "there is no `{modifier}`. Behind the type only `:unique` and `:optional` can stand"
                ));
            }
        };
        if std::mem::replace(flag, true) {
            return Err(format!("`{word}` is written twice"));
        }
    }
    if field.is_unique && !kind.info().can_be_unique {
        return Err(format!(
            "`{}` cannot be unique. Leave `:unique` away",
            kind.info().word
        ));
    }
    Ok((field, column))
}

/// Returns the name of one row of `plural`, in snake case, by the rules of the design.
pub fn singular(plural: &str) -> String {
    let (head, last) = match plural.rfind('_') {
        Some(at) => plural.split_at(at + 1),
        None => ("", plural),
    };
    let ends = |endings: &[&str]| endings.iter().any(|ending| last.ends_with(ending));
    let one = if let Some(stem) = last.strip_suffix("ies") {
        format!("{stem}y")
    } else if ends(&["sses", "shes", "ches", "xes", "zzes"]) {
        last.strip_suffix("es").unwrap_or(last).to_owned()
    } else if ends(&["ss", "us", "is"]) {
        last.to_owned()
    } else {
        last.strip_suffix('s').unwrap_or(last).to_owned()
    };
    match one.is_empty() {
        true => plural.to_owned(),
        false => format!("{head}{one}"),
    }
}

/// The name of the module that `#[entity]` puts beside the struct `pascal`: the rule of `snake` in the macros of
/// `pravel-orm`, which parts `Top10List` as `top10_list` and `ABTest` as `ab_test`.
pub fn module_name(pascal: &str) -> String {
    let mut output = String::new();
    let mut previous = '_';
    let mut rest = pascal.chars().peekable();
    while let Some(letter) = rest.next() {
        let word_ended = previous.is_ascii_lowercase() || previous.is_ascii_digit();
        let word_begins =
            previous.is_ascii_uppercase() && rest.peek().is_some_and(char::is_ascii_lowercase);
        if letter.is_ascii_uppercase() && (word_ended || word_begins) {
            output.push('_');
        }
        output.extend(letter.to_lowercase());
        previous = letter;
    }
    output
}

/// The names that the files of a resource use for something else than the entity (rule GR3).
const TAKEN: [&str; 18] = [
    "Option",
    "String",
    "Vec",
    "Result",
    "Box",
    "Arc",
    "Value",
    "Json",
    "Uuid",
    "Decimal",
    "Database",
    "Repository",
    "Entity",
    "Model",
    "Migration",
    "Migrator",
    "Dto",
    "StatusCode",
];

/// Returns the name of the entity of the resource `plural`. `marker` is the name of the marker of the database. Fails
/// when the singular is a name that the files use otherwise, or a Rust keyword.
pub fn entity_name(plural: &Name, marker: &str) -> Result<Name, String> {
    let one = singular(&plural.snake());
    let refused = |why: String| {
        format!(
            "the entity of `{}` would be {why}. Nothing was changed. Choose another name",
            plural.kebab()
        )
    };
    let name = Name::parse(&one).map_err(|_| refused(format!("the Rust keyword `{one}`")))?;
    let pascal = name.pascal();
    if TAKEN.contains(&pascal.as_str()) || pascal == marker {
        return Err(refused(format!(
            "`{pascal}`, a name that the files use for something else"
        )));
    }
    // The macro derives the module from the struct, which can give another word than the name on the command line.
    let module = module_name(&pascal);
    if is_keyword(&module) || module == "dto" {
        return Err(refused(format!(
            "`{pascal}`, whose module `{module}` cannot be used"
        )));
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GR2: every type with every modifier that it takes.
    #[test]
    fn gr2_every_type_with_every_modifier() {
        for kind in FieldType::ALL {
            let word = kind.info().word;
            for (suffix, is_unique, is_optional) in [
                ("", false, false),
                (":optional", false, true),
                (":unique", true, false),
                (":unique:optional", true, true),
                (":optional:unique", true, true),
            ] {
                let argument = format!("a_b2:{word}{suffix}");
                let read = parse(&[&argument]);
                if is_unique && !kind.info().can_be_unique {
                    let error = read.unwrap_err();
                    assert!(error.contains("cannot be unique"), "{error}");
                    continue;
                }
                let field = Field {
                    name: "a_b2".to_owned(),
                    kind,
                    is_unique,
                    is_optional,
                };
                assert_eq!(read.unwrap(), [field], "{argument}");
            }
        }
        let other_words = parse(&["done:boolean:nullable"]).unwrap();
        assert_eq!(other_words, parse(&["done:bool:optional"]).unwrap());
        assert_eq!(parse(&[]).unwrap(), []);
    }

    /// GR2: each mistake is told with what to do.
    #[test]
    fn gr2_every_mistake() {
        for (argument, reason) in [
            ("price", "it has no type"),
            ("price:", "it has no type"),
            ("price:money", "there is no type `money`"),
            ("price:int", "Use `i64` for whole numbers"),
            ("price:i64:min", "there is no `min`"),
            ("price:i64:unique:unique", "`unique` is written twice"),
            ("price:i64:optional:nullable", "`optional` is written twice"),
            ("price:json:unique", "`json` cannot be unique"),
            ("inStock:bool", "write the name as `in_stock`"),
            ("a__b:bool", "write the name as `a_b`"),
            ("type:string", "`type` is a Rust keyword"),
            ("Self:string", "`Self` is a Rust keyword"),
            ("id:i64", "`id` already"),
            ("../x:i64", "write the name with letters"),
            (":i64", "write the name with letters"),
        ] {
            let error = parse(&[argument]).unwrap_err();
            assert!(error.contains(reason), "{argument}: {error}");
        }
        let error = parse(&["a1:i64", "a_1:i64"]).unwrap_err();
        assert!(error.contains("column `A1` already"), "{error}");
    }

    /// GR2: all mistakes are reported in one text.
    #[test]
    fn gr2_mistakes_together() {
        let error = parse(&["price:number", "name:string", "inStock:bool", "id:i64"]).unwrap_err();
        assert_eq!(
            error,
            "3 fields are wrong. Nothing was changed\n  \
             `price:number`: there is no type `number`. Use `i64` for whole numbers, `f64` or `decimal` for others\n  \
             `inStock:bool`: write the name as `in_stock`\n  \
             `id:i64`: every resource has `id` already. Leave the field out\n\
             A field is `name:type`, with `:unique` or `:optional` behind it. \
             Types: string, text, i32, i64, f64, bool, date, datetime, uuid, decimal, json"
        );
        assert!(parse(&["x"]).unwrap_err().starts_with("1 field is wrong"));
    }

    /// Section 2.3: the singular of the last word.
    #[test]
    fn singular_names() {
        for (plural, one) in [
            ("products", "product"),
            ("categories", "category"),
            ("boxes", "box"),
            ("sizes", "size"),
            ("prizes", "prize"),
            ("buzzes", "buzz"),
            ("movies", "movy"),
            ("classes", "class"),
            ("matches", "match"),
            ("order_items", "order_item"),
            ("news", "new"),
            ("status", "status"),
            ("analysis", "analysis"),
            ("sheep", "sheep"),
            ("product", "product"),
            ("s", "s"),
        ] {
            assert_eq!(singular(plural), one, "{plural}");
        }
    }

    /// The module of the entity is named as the macro names it.
    #[test]
    fn the_module_of_an_entity() {
        for (plural, module) in [
            ("order-items", "order_item"),
            ("top-10-lists", "top10_list"),
            ("a-b-tests", "ab_test"),
            ("v2-keys", "v2_key"),
        ] {
            let one = entity_name(&Name::parse(plural).unwrap(), "MainDb").unwrap();
            assert_eq!(module_name(&one.pascal()), module, "{plural}");
        }
    }

    /// GR3: a singular that the files use otherwise, or a keyword, is refused.
    #[test]
    fn gr3_names_that_are_taken() {
        let entity = |plural: &str| entity_name(&Name::parse(plural).unwrap(), "MainDb");
        assert_eq!(entity("order-items").unwrap().pascal(), "OrderItem");
        for plural in [
            "options",
            "values",
            "main-dbs",
            "matches",
            "types",
            "dtos",
            "status-codes",
        ] {
            let error = entity(plural).unwrap_err();
            assert!(error.contains("Nothing was changed"), "{error}");
        }
    }
}
