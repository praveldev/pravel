//! What `migration:generate` writes: the migration made from the answer of the tool (rule CO19). The answer holds names
//! and texts of the database and of the entities, so none of them may end a Rust string or comment, or act on a
//! terminal.

use serde_json::Value;

use crate::cargo;

/// The answer of `migration:generate`.
#[derive(Debug)]
pub struct Generated {
    /// The statements that make the change.
    pub up: Vec<String>,
    /// The statements that take it back.
    down: Vec<String>,
    /// What is not written: the table with its column or index, and why.
    pub left_out: Vec<(String, String)>,
    /// What the tool says besides.
    pub notes: Vec<String>,
    /// The kind of the database, as the tool names it.
    kind: &'static str,
    /// The variant of `DbBackend` of that kind.
    backend: &'static str,
}

impl Generated {
    /// Reads the answer. `None` when it has not the expected shape, or names a kind of database that has no
    /// migrations from here.
    pub fn read(answer: &Value) -> Option<Self> {
        let texts = |key: &str| -> Option<Vec<String>> {
            let list = answer.get(key)?.as_array()?;
            list.iter()
                .map(|one| one.as_str().map(str::to_owned))
                .collect()
        };
        let left_out = answer.get("left_out")?.as_array()?;
        let left_out = left_out
            .iter()
            .map(|one| {
                let table = one.get("table")?.as_str()?;
                let name = match one.get("name").and_then(Value::as_str) {
                    Some(name) => format!("{table}.{name}"),
                    None => table.to_owned(),
                };
                let reason = one.get("reason")?.as_str()?;
                Some((safe(&name), safe(reason)))
            })
            .collect::<Option<_>>()?;
        let (kind, backend) = match answer.get("kind")?.as_str()? {
            "SQLite" => ("SQLite", "Sqlite"),
            "PostgreSQL" => ("PostgreSQL", "Postgres"),
            _ => return None,
        };
        Some(Self {
            up: texts("up")?,
            down: texts("down")?,
            left_out,
            notes: texts("notes")?.iter().map(|note| safe(note)).collect(),
            kind,
            backend,
        })
    }

    /// The content of the migration, formatted when `rustfmt` is there. A note about `down` stands above it.
    pub fn migration_rs(&self) -> String {
        let mut text = format!(
            "//! Written by `pravel migration:generate` for {}. Read it before it runs. Do not change it after it has \
             run\n//! somewhere: write a new migration.\n",
            self.kind
        );
        if !self.left_out.is_empty() {
            text.push_str("//!\n//! Not written, decide yourself:\n");
            for (name, reason) in &self.left_out {
                text.push_str(&format!("//! - `{name}`: {reason}\n"));
            }
        }
        let about_down: String = self
            .notes
            .iter()
            .filter(|note| note.contains("`down`"))
            .map(|note| format!("\n    ///\n    /// {note}"))
            .collect();
        let up = self.run_sql(&self.up);
        let down = self.run_sql(&self.down);
        text.push_str(&format!(
            "\nuse pravel_orm::migrations::*;\n\n/// Changes the database.\n#[derive(DeriveMigrationName)]\npub struct \
             Migration;\n\n#[async_trait::async_trait]\nimpl MigrationTrait for Migration {{\n    /// Makes the \
             change. Fails when the database does.\n    async fn up(&self, manager: &SchemaManager) -> Result<(), \
             DbErr> {{\n{up}\n    }}\n\n    /// Takes the change back. Fails when the database does.{about_down}\n    \
             async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {{\n{down}\n    }}\n}}\n"
        ));
        cargo::rustfmt(&text).unwrap_or(text)
    }

    /// The body of `up` or `down`.
    fn run_sql(&self, statements: &[String]) -> String {
        let list: String = statements
            .iter()
            .map(|sql| format!("\n                {},", literal(sql)))
            .collect();
        let end = match list.is_empty() {
            true => "",
            false => "\n            ",
        };
        format!(
            "        run_sql(\n            manager,\n            DbBackend::{},\n            &[{list}{end}],\n        \
             )\n        .await",
            self.backend
        )
    }
}

/// Tells whether a character can act on a terminal or reorder what is shown, which `rustc` refuses in a source too.
fn is_unsafe(character: char) -> bool {
    character.is_control()
        || matches!(character, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Returns `text` as one line with nothing in it that acts, for a comment or a terminal.
pub fn safe(text: &str) -> String {
    text.chars()
        .map(|character| match is_unsafe(character) {
            true => ' ',
            false => character,
        })
        .collect()
}

/// Returns a line of JSON for a terminal: what `serde_json` leaves as it is and could act is escaped.
pub fn json_line(line: &str) -> String {
    let mut safe = String::with_capacity(line.len());
    for character in line.chars() {
        match is_unsafe(character) {
            // All of them are in the basic plane: one escape each.
            true => safe.push_str(&format!("\\u{:04x}", u32::from(character))),
            false => safe.push(character),
        }
    }
    safe
}

/// Returns a statement as a string of Rust: a raw string with as many `#` as its text needs, or an escaped one when a
/// raw string cannot hold it (a carriage return, a mark that reorders text).
fn literal(sql: &str) -> String {
    let is_raw = sql
        .chars()
        .all(|one| one == '\n' || one == '\t' || !is_unsafe(one));
    if !is_raw {
        return format!("{sql:?}");
    }
    let mut marks = "#".to_owned();
    while sql.contains(&format!("\"{marks}")) {
        marks.push('#');
    }
    format!("r{marks}\"{sql}\"{marks}")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// CO19: no text of the answer ends a string or a comment, a note about `down` stands above it, and MySQL has no
    /// migration.
    #[test]
    fn co19_nothing_breaks_out() {
        assert_eq!(literal("a \"b\""), "r#\"a \"b\"\"#");
        assert_eq!(literal("\"# \"##"), "r###\"\"# \"##\"###");
        assert_eq!(literal("a\r\n"), "\"a\\r\\n\"");
        assert_eq!(literal("a\u{202e}"), "\"a\\u{202e}\"");
        let mut answer = json!({
            "kind": "SQLite", "up": ["X \"#"], "down": [], "notes": ["`down` deletes\ndata"],
            "left_out": [{"table": "t\nfn x() {}", "name": null, "reason": "r\r\u{2028}s"}],
        });
        let text = Generated::read(&answer).unwrap().migration_rs();
        assert!(text.contains("//! - `t fn x() {}`: r  s\n"), "{text}");
        assert!(text.contains("r##\"X \"#\"##"), "{text}");
        assert!(text.contains("&[]"), "{text}");
        assert!(
            text.contains("    /// `down` deletes data\n    async fn down"),
            "{text}"
        );
        answer["kind"] = json!("PostgreSQL");
        let text = Generated::read(&answer).unwrap().migration_rs();
        assert!(text.contains("DbBackend::Postgres,"), "{text}");
        answer["kind"] = json!("MySQL");
        assert!(Generated::read(&answer).is_none());
    }
}
