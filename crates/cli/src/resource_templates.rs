//! The files of a resource with fields (section 3 of the design, with the corrections of section 13). They are in
//! `rustfmt` format for names of up to 20 letters.

use crate::{
    cargo,
    fields::{Field, FieldType, module_name},
    names::Name,
};

/// What the files of one resource are made of.
pub struct Resource<'a> {
    /// The name of the resource, as `order_items`.
    name: &'a Name,
    /// The name of one row, as `order_item`.
    one: &'a Name,
    /// The fields, at least one.
    fields: &'a [Field],
    /// The path of the marker of the database, `crate::database::MainDb`.
    database: &'a str,
    /// Whether a `#[global]` module of the library exports that database, so that no module imports it.
    is_global: bool,
}

impl<'a> Resource<'a> {
    /// Gathers what the files are made of.
    pub fn new(
        name: &'a Name,
        one: &'a Name,
        fields: &'a [Field],
        database: &'a str,
        is_global: bool,
    ) -> Self {
        Self {
            name,
            one,
            fields,
            database,
            is_global,
        }
    }

    /// The name of the entity, the struct of one row.
    pub fn entity(&self) -> String {
        self.one.pascal()
    }

    /// The name of the marker, the last part of its path.
    fn marker(&self) -> &str {
        last(self.database)
    }

    /// `src/<name>/mod.rs`.
    pub fn mod_rs(&self) -> String {
        let (snake, pascal) = (self.name.snake(), self.name.pascal());
        let (one, single) = (self.one.snake(), self.one.pascal());
        let mut files = [
            (
                "dto".to_owned(),
                vec![
                    format!("Create{single}Dto"),
                    format!("Find{pascal}Dto"),
                    format!("{pascal}Page"),
                    format!("Update{single}Dto"),
                ],
            ),
            (
                format!("{one}_entity"),
                vec![single.clone(), module_name(&single)],
            ),
            (
                format!("{snake}_controller"),
                vec![format!("{pascal}Controller")],
            ),
            (format!("{snake}_module"), vec![format!("{pascal}Module")]),
            (format!("{snake}_service"), vec![format!("{pascal}Service")]),
        ];
        files.sort_by(|a, b| a.0.cmp(&b.0));
        let mods: String = files
            .iter()
            .map(|(file, _)| format!("pub mod {file};\n"))
            .collect();
        let uses: String = files
            .iter_mut()
            .map(|(file, names)| {
                names.sort();
                match names.as_slice() {
                    [only] => format!("pub use self::{file}::{only};\n"),
                    _ => list(&format!("pub use self::{file}::{{"), names, "};") + "\n",
                }
            })
            .collect();
        format!(
            "//! The {snake} feature. This file lists the files of the folder and exports their types, like an \
             `index.ts`.\n\n{mods}\n{uses}"
        )
    }

    /// `src/<name>/<one>_entity.rs`.
    pub fn entity_rs(&self) -> String {
        let (snake, single) = (self.name.snake(), self.one.pascal());
        let fields: String = self
            .fields
            .iter()
            .map(|field| {
                let unique = if field.is_unique {
                    "    #[unique]\n"
                } else {
                    ""
                };
                let attribute = field.kind.info().attribute;
                let attribute = attribute.map_or(String::new(), |one| format!("    {one}\n"));
                let kind = rust_type(field, field.is_optional);
                format!("{unique}{attribute}    pub {}: {kind},\n", field.name)
            })
            .collect();
        format!(
            r#"//! The table `{snake}`.

use pravel_orm::prelude::*;

/// A row of `{snake}`, and what the routes answer.
// Put `#[exclude]` on a field that no answer may show.
#[entity("{snake}")]
pub struct {single} {{
    #[primary_key]
    pub id: i64,
{fields}}}
"#
        )
    }

    /// `src/<name>/dto.rs`.
    pub fn dto_rs(&self) -> String {
        let (snake, kebab, pascal) = (self.name.snake(), self.name.kebab(), self.name.pascal());
        let single = self.one.pascal();
        let one = module_name(&single);
        let fields = |is_update: bool| -> String {
            self.fields
                .iter()
                .map(|field| {
                    let rule = match field.kind {
                        FieldType::String | FieldType::Text => "    #[is_not_empty]\n",
                        _ => "",
                    };
                    let kind = rust_type(field, is_update || field.is_optional);
                    format!("{rule}    pub {}: {kind},\n", field.name)
                })
                .collect()
        };
        let (create, update) = (fields(false), fields(true));
        let active = format!(
            "#[dto]\n#[derive(DeriveIntoActiveModel)]\n#[sea_orm(active_model = \"{one}::ActiveModel\")]"
        );
        format!(
            r#"//! What the {snake} routes receive and return.

use pravel_orm::prelude::*;
use pravel_validation::dto;

use super::{{{single}, {one}}};

/// Body of `POST /{kebab}`.
{active}
pub struct Create{single}Dto {{
{create}}}

/// Body of `PATCH /{kebab}/:id`. A field that is not sent, or is `null`, stays as it is.
{active}
pub struct Update{single}Dto {{
{update}}}

/// Query of `GET /{kebab}`: `?page=1&limit=20`.
#[dto]
pub struct Find{pascal}Dto {{
    #[min(1)]
    #[max(100_000)]
    pub page: Option<u64>,
    #[min(1)]
    #[max(100)]
    pub limit: Option<u64>,
}}

/// One page of {snake}.
#[dto(response)]
pub struct {pascal}Page {{
    pub items: Vec<{single}>,
    /// How many there are on all pages.
    pub total: u64,
}}
"#
        )
    }

    /// `src/<name>/<name>_service.rs`.
    pub fn service_rs(&self) -> String {
        let (snake, pascal) = (self.name.snake(), self.name.pascal());
        let single = self.one.pascal();
        let one = module_name(&single);
        let imports = use_super(&[
            format!("Create{single}Dto"),
            format!("Find{pascal}Dto"),
            single.clone(),
            format!("{pascal}Page"),
            format!("Update{single}Dto"),
            one.clone(),
        ]);
        let (database, marker) = (self.database, self.marker());
        let update = update_signature(&single);
        format!(
            r#"//! Business logic of the {snake} feature.

use pravel::prelude::*;
use pravel_orm::{{FindOptions, Repository}};

{imports}
use {database};

/// Business logic of the {snake} feature. A missing row is a 404 and a taken unique value a 409, through the
/// `OrmExceptionFilter` of the controller.
#[injectable]
impl {pascal}Service {{
    fn constructor({snake}: Repository<{single}, {marker}>);

    /// Stores a new row. Fails when a unique value is taken.
    pub async fn create(dto: Create{single}Dto) -> Result<{single}> {{
        self.{snake}.insert(dto).await
    }}

    /// Returns one page, the oldest row first.
    pub async fn find_all(query: Find{pascal}Dto) -> Result<{pascal}Page> {{
        let (page, limit) = (query.page.unwrap_or(1), query.limit.unwrap_or(20));
        let options = FindOptions::<{one}::Entity>::new()
            .order_by_asc({one}::Id)
            .skip(page.saturating_sub(1) * limit)
            .take(limit);
        let (items, total) = self.{snake}.find_and_count(options).await?;
        Ok({pascal}Page {{ items, total }})
    }}

    /// Returns one row. Fails when there is none.
    pub async fn find_one(id: i64) -> Result<{single}> {{
        self.{snake}.find_one_by_id_or_fail(id).await
    }}

    /// Changes the fields that are set. Fails when there is no such row or a unique value is taken.
{update} {{
        self.{snake}.update_by_id(id, dto).await
    }}

    /// Deletes a row. Fails when there is none.
    pub async fn remove(id: i64) -> Result<()> {{
        self.{snake}.delete_by_id_or_fail(id).await
    }}
}}
"#
        )
    }

    /// `src/<name>/<name>_controller.rs`.
    pub fn controller_rs(&self) -> String {
        let (snake, kebab, pascal) = (self.name.snake(), self.name.kebab(), self.name.pascal());
        let single = self.one.pascal();
        let imports = use_super(&[
            format!("Create{single}Dto"),
            format!("Find{pascal}Dto"),
            single.clone(),
            format!("{pascal}Page"),
            format!("{pascal}Service"),
            format!("Update{single}Dto"),
        ]);
        let update = update_signature(&single);
        format!(
            r#"//! HTTP routes of the {snake} feature.

use pravel::prelude::*;
use pravel_orm::OrmExceptionFilter;

{imports}

/// Serves `/{kebab}`.
#[controller("{kebab}")]
#[use_filters(OrmExceptionFilter)]
impl {pascal}Controller {{
    fn constructor({snake}_service: {pascal}Service);

    /// Answers `POST /{kebab}`.
    #[post]
    pub async fn create(dto: Create{single}Dto) -> Result<{single}> {{
        self.{snake}_service.create(dto).await
    }}

    /// Answers `GET /{kebab}?page=1&limit=20`.
    #[get]
    pub async fn find_all(query: Find{pascal}Dto) -> Result<{pascal}Page> {{
        self.{snake}_service.find_all(query).await
    }}

    /// Answers `GET /{kebab}/:id`.
    #[get(":id")]
    pub async fn find_one(id: i64) -> Result<{single}> {{
        self.{snake}_service.find_one(id).await
    }}

    /// Answers `PATCH /{kebab}/:id`.
    #[patch(":id")]
{update} {{
        self.{snake}_service.update(id, dto).await
    }}

    /// Answers `DELETE /{kebab}/:id`.
    #[delete(":id")]
    #[http_code(StatusCode::NO_CONTENT)]
    pub async fn remove(id: i64) -> Result<()> {{
        self.{snake}_service.remove(id).await
    }}
}}
"#
        )
    }

    /// `src/<name>/<name>_module.rs`.
    pub fn module_rs(&self) -> String {
        let (snake, pascal) = (self.name.snake(), self.name.pascal());
        let single = self.one.pascal();
        let imports = use_super(&[
            single.clone(),
            format!("{pascal}Controller"),
            format!("{pascal}Service"),
        ]);
        let (database, marker) = (self.database, self.marker());
        // With the import as well, the database would have two sources, which does not compile.
        let (orm, imported) = match self.is_global {
            true => ("Repository".to_owned(), String::new()),
            false => (
                "{OrmModule, Repository}".to_owned(),
                format!("    imports = [OrmModule<{marker}>],\n"),
            ),
        };
        format!(
            r#"//! Module of the {snake} feature.

use pravel::prelude::*;
use pravel_orm::{orm};

{imports}
use {database};

/// Owns the {snake} feature.
#[module(
{imported}    controllers = [{pascal}Controller],
    providers = [{pascal}Service, Repository<{single}, {marker}>],
)]
pub struct {pascal}Module;
"#
        )
    }

    /// The migration that creates the table.
    pub fn migration_rs(&self) -> String {
        let snake = self.name.snake();
        let mut calls = vec![
            format!(".table(\"{snake}\")"),
            ".col(big_pk_auto(\"id\"))".to_owned(),
        ];
        calls.extend(self.fields.iter().map(column));
        let table = chain("        ", "", "table", &calls);
        format!(
            r#"//! Creates the table `{snake}`. Do not change it after it has run somewhere: write a new migration.

use pravel_orm::migrations::*;

/// Creates the table `{snake}`.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {{
    /// Creates the table. Fails when the database does.
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {{
        let mut table = Table::create();
{table}
        manager.create_table(table).await
    }}

    /// Drops the table with its rows. Fails when the database does.
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {{
        manager
            .drop_table(Table::drop().table("{snake}").to_owned())
            .await
    }}
}}
"#
        )
    }

    /// `tests/<name>.rs`, for the library `krate` whose migrator has the path `migrator`.
    pub fn test_rs(&self, krate: &str, migrator: &str) -> String {
        let (snake, kebab, pascal) = (self.name.snake(), self.name.kebab(), self.name.pascal());
        let marker = self.marker();
        let mut uses = [
            self.database.to_owned(),
            migrator.to_owned(),
            format!("crate::{snake}::{pascal}Module"),
        ];
        // As `rustfmt` sorts them: segment by segment.
        uses.sort_by(|a, b| a.split("::").cmp(b.split("::")));
        let uses: String = uses
            .iter()
            .map(|path| format!("use {krate}{};\n", path.trim_start_matches("crate")))
            .collect();
        let migrator = last(migrator);
        let body: Vec<String> = self
            .fields
            .iter()
            .map(|field| format!("        \"{}\": {}", field.name, sample(field)))
            .collect();
        let body = body.join(",\n");
        // A statement `let <name> = agent..;` with these calls.
        let request =
            |name: &str, calls: &[String]| chain("    ", &format!("let {name} = "), "agent", calls);
        // Calls that send what `call` makes.
        let sent = |calls: &[String]| {
            let mut calls = calls.to_vec();
            calls.extend([".send()", ".await", ".unwrap()"].map(str::to_owned));
            calls
        };
        let post = sent(&[format!(".post(\"/{kebab}\")"), ".json(&body)".to_owned()]);
        let created = request("created", &post);
        let mut mistakes = String::new();
        if self.fields.iter().any(|field| field.is_unique) {
            let taken = request("taken", &post);
            mistakes += &format!("\n{taken}\n    assert_eq!(taken.status, StatusCode::CONFLICT);");
        }
        if self.fields.iter().any(|field| !field.is_optional) {
            let calls = [
                format!(".post(\"/{kebab}\")"),
                ".json(json!({}))".to_owned(),
            ];
            let empty = request("empty", &calls);
            mistakes += &format!(
                "\n{empty}\n    let empty = empty.send().await.unwrap();\n    \
                 assert_eq!(empty.status, StatusCode::BAD_REQUEST);"
            );
        }
        if !mistakes.is_empty() {
            mistakes.push('\n');
        }
        let page = sent(&[format!(".get(\"/{kebab}?page=1&limit=10\")")]);
        let page = request("page", &page);
        // The last field gets its second value, and the answer has to show it.
        let (changed, shown) = self.fields.last().map_or_else(Default::default, |field| {
            let (column, value) = (&field.name, field.kind.info().other);
            let calls = [
                format!(".patch(\"/{kebab}/1\")"),
                format!(".json(json!({{ \"{column}\": {value} }}))"),
            ];
            let shown = assert_eq_line(
                &format!("changed[\"{column}\"]"),
                &format!("json!({value})"),
            );
            (request("changed", &calls), shown)
        });
        let deleted = sent(&[format!(".delete(\"/{kebab}/1\")")]);
        let deleted = request("deleted", &deleted);
        let gone = request("gone", &sent(&[format!(".get(\"/{kebab}/1\")")]));
        format!(
            r#"//! The {snake} routes on SQLite in memory: no port and no file is opened.

use std::sync::Arc;

use pravel::prelude::*;
use pravel_orm::{{Database, OrmOptions}};
use pravel_testing::{{Test, request}};

{uses}
/// A row of `{snake}` is created, listed, changed and deleted, and mistakes have their status codes.
#[tokio::test]
async fn {snake}_go_through_crud() {{
    let options = OrmOptions::new("sqlite::memory:").migrations::<{migrator}>();
    let database = Database::<{marker}>::connect(&options).await.unwrap();
    let module = Test::create_testing_module::<{pascal}Module>()
        .override_provider::<Database<{marker}>>()
        .use_value(Arc::new(database))
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let agent = request(&app);

    let body = json!({{
{body}
    }});
{created}
    assert_eq!(created.status, StatusCode::CREATED);
    let created: Value = created.json().unwrap();
{mistakes}
{page}
    let page: Value = page.json().unwrap();
    assert_eq!(page, json!({{ "items": [created], "total": 1 }}));

{changed}
    let changed = changed.send().await.unwrap();
    assert_eq!(changed.status, StatusCode::OK);
    let changed: Value = changed.json().unwrap();
{shown}
{deleted}
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
{gone}
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
    app.close().await.unwrap();
}}
"#
        )
    }
}

/// `src/database/mod.rs` with the marker `MainDb`, whose options run the migrator of the path `migrator` and list the
/// entity of the path `entity`. Without `has_sqlite` the application uses another database, and there is no file to
/// fall back to.
pub fn database_rs(migrator: &str, entity: &str, has_sqlite: bool) -> String {
    let name = last(migrator);
    let (description, url) = match has_sqlite {
        true => (
            "    /// Reads `DATABASE_URL` and runs the new migrations at the start. Without it, a development build \
             uses the file\n    /// `app.db`, and a release build fails.",
            r#"        let url = match std::env::var("DATABASE_URL") {
            Ok(url) => url,
            Err(_) if cfg!(debug_assertions) => "sqlite:app.db?mode=rwc".to_owned(),
            Err(_) => return Err(InternalServerErrorException::new("set DATABASE_URL").into()),
        };"#,
        ),
        false => (
            "    /// Reads `DATABASE_URL`, without which the start fails.",
            r#"        let url = std::env::var("DATABASE_URL").unwrap_or_default();"#,
        ),
    };
    let text = format!(
        r#"//! The connection to the database (`TypeOrmModule.forRoot`).

use pravel::prelude::*;
use pravel_orm::OrmOptions;

use {migrator};

/// Names the database.
pub struct MainDb;

impl ModuleOptions for MainDb {{
    type Options = OrmOptions;
    type Imports = ();

{description}
    async fn create((): ()) -> Result<OrmOptions> {{
{url}
        Ok(OrmOptions::new(url).migrations::<{name}>().entities(|list| list.register({entity})))
    }}
}}
"#
    );
    cargo::rustfmt(&text).unwrap_or(text)
}

/// `src/migrations/mod.rs` with the migration of the module `migration`.
pub fn migrator_rs(migration: &str) -> String {
    let entry = format!("Box::new({migration}::Migration)");
    // `array_width` of `rustfmt`.
    let entries = match entry.len() <= 60 {
        true => format!("vec![{entry}]"),
        false => format!("vec![\n            {entry},\n        ]"),
    };
    format!(
        r#"//! The migrations of the database.

pub mod {migration};

use pravel_orm::migrations::*;

/// Lists the migrations, the oldest first.
pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {{
    /// Returns every migration of the application.
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {{
        {entries}
    }}
}}
"#
    )
}

/// The `use super::{..};` of the types that a file of the feature needs.
fn use_super(names: &[String]) -> String {
    let mut names = names.to_vec();
    names.sort();
    list("use super::{", &names, "};")
}

/// The head of the method `update` of the service and the controller, broken as `rustfmt` does when it is too long.
fn update_signature(single: &str) -> String {
    let parameters = ["id: i64".to_owned(), format!("dto: Update{single}Dto")];
    let head = "    pub async fn update(";
    let tail = format!(") -> Result<{single}>");
    let one = format!("{head}{}{tail}", parameters.join(", "));
    // The line ends with ` {`.
    if one.len() <= 98 {
        return one;
    }
    let lines: String = parameters
        .iter()
        .map(|one| format!("\n        {one},"))
        .collect();
    format!("{head}{lines}\n    {tail}")
}

/// Writes `head`, `items` and `tail` on one line when it has at most 98 characters, and otherwise as `rustfmt` does: the
/// items in one line of their own, or in lines that are filled up to 99.
fn list(head: &str, items: &[String], tail: &str) -> String {
    let one = format!("{head}{}{tail}", items.join(", "));
    if one.len() <= 98 {
        return one;
    }
    // All items on one line of their own, when they fit with the indent and the comma.
    let all = items.join(", ");
    if all.len() <= 95 {
        return format!("{head}\n    {all},\n{tail}");
    }
    let mut lines = Vec::new();
    let mut line = "   ".to_owned();
    for item in items {
        if line.len() + item.len() + 2 > 99 && !line.trim().is_empty() {
            lines.push(std::mem::replace(&mut line, "   ".to_owned()));
        }
        line.push_str(&format!(" {item},"));
    }
    lines.push(line);
    format!("{head}\n{}\n{tail}", lines.join("\n"))
}

/// Writes the statement `<head><root><calls>;` as `rustfmt` does: on one line when the chain has at most 60 characters,
/// and otherwise with each call on a line of its own. A last call of several lines stays behind the calls before it when
/// they are short, as `rustfmt` lets it.
pub fn chain(indent: &str, head: &str, root: &str, calls: &[String]) -> String {
    let one = format!("{root}{}", calls.concat());
    if one.len() <= 60 {
        return format!("{indent}{head}{one};");
    }
    if let Some((last, before)) = calls.split_last()
        && last.contains('\n')
    {
        let before = format!("{root}{}", before.concat());
        if before.len() <= 55 {
            let last = last.replace("\n    ", "\n");
            return format!("{indent}{head}{before}{last};");
        }
    }
    let calls: String = calls
        .iter()
        .map(|call| format!("\n{indent}    {call}"))
        .collect();
    format!("{indent}{head}{root}{calls};")
}

/// Writes `assert_eq!(<left>, <right>);` as `rustfmt` does: the sides get lines of their own when together they are longer
/// than 60 characters.
fn assert_eq_line(left: &str, right: &str) -> String {
    match left.len() + right.len() + 2 <= 60 {
        true => format!("    assert_eq!({left}, {right});"),
        false => format!("    assert_eq!(\n        {left},\n        {right}\n    );"),
    }
}

/// The call of the migration that declares the column of `field`.
fn column(field: &Field) -> String {
    let info = field.kind.info();
    let suffix = match (field.is_optional, field.is_unique) {
        (true, _) => "_null",
        (false, true) => "_uniq",
        (false, false) => "",
    };
    // `decimal_len` has the suffix at its end too: `decimal_len_null`.
    let declared = format!(
        "{}{suffix}(\"{}\"{})",
        info.column, field.name, info.column_arguments
    );
    if !(field.is_optional && field.is_unique) {
        return format!(".col({declared})");
    }
    let one = format!("{declared}.unique_key().take()");
    match one.len() <= 60 {
        true => format!(".col({one})"),
        false => format!(
            ".col(\n                {declared}\n                    .unique_key()\n                    \
             .take(),\n            )"
        ),
    }
}

/// The type of `field` in Rust, in an `Option` when it can be missing there.
fn rust_type(field: &Field, is_optional: bool) -> String {
    let rust = field.kind.info().rust;
    match is_optional {
        true => format!("Option<{rust}>"),
        false => rust.to_owned(),
    }
}

/// The value of `field` in the test.
fn sample(field: &Field) -> String {
    let sample = field.kind.info().sample;
    sample.map_or_else(|| format!("\"{}\"", field.name), str::to_owned)
}

/// The last part of a path of Rust.
fn last(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path)
}
