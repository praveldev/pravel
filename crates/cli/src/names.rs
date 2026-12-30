//! Names given on the command line, in the forms the templates need (rules CN1 and CN2).

/// Rust keywords of every edition, reserved words included. None of them can name a module or a crate.
const KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "static", "struct", "super", "trait", "true", "try", "type", "typeof",
    "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

/// Tells whether `word` is a Rust keyword or a reserved word.
pub fn is_keyword(word: &str) -> bool {
    KEYWORDS.contains(&word)
}

/// Crate names that would break the build of an application of the same name: the standard crates, pravel and the
/// dependencies of the generated project.
const RESERVED_CRATES: &[&str] = &[
    "test",
    "core",
    "std",
    "alloc",
    "proc_macro",
    "pravel",
    "pravel_testing",
    "tokio",
    "tracing_subscriber",
];

/// A checked name in the forms the templates need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    /// The words in lower case, never empty.
    words: Vec<String>,
}

impl Name {
    /// Splits a name into words. Fails with a message for the user (rules CN1 and CN2).
    ///
    /// Words end at `-` and `_` and where the case changes: `catToys`, `CatToys`, `cat-toys` and `cat_toys` give
    /// `cat` and `toys`, and `HTTPServer` gives `http` and `server`. Digits stay with the word before them.
    pub fn parse(text: &str) -> Result<Self, String> {
        let valid_chars = text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        let starts_with_letter = text.chars().next().is_some_and(|c| c.is_ascii_alphabetic());
        if !valid_chars || !starts_with_letter {
            return Err(format!(
                "`{text}` is not a name. Use letters, digits, `-` and `_`, starting with a letter"
            ));
        }
        let words = split_words(text);
        let name = Self { words };
        let snake = name.snake();
        if is_keyword(&snake) {
            return Err(format!(
                "`{text}` is a Rust keyword and cannot name a module. Choose another name"
            ));
        }
        Ok(name)
    }

    /// Like [`Name::parse`], and also refuses the names of crates that an application of that name would
    /// shadow (rule CN2): `test`, `core`, `std`, `alloc`, `pravel` and the generated dependencies.
    pub fn parse_package(text: &str) -> Result<Self, String> {
        let name = Self::parse(text)?;
        if RESERVED_CRATES.contains(&name.snake().as_str()) {
            return Err(format!(
                "`{text}` is the name of a crate the application depends on or that Rust provides. Choose another name"
            ));
        }
        Ok(name)
    }

    /// Returns `cat_toys`.
    pub fn snake(&self) -> String {
        self.words.join("_")
    }

    /// Returns `cat-toys`.
    pub fn kebab(&self) -> String {
        self.words.join("-")
    }

    /// Returns `CatToys`.
    pub fn pascal(&self) -> String {
        self.words
            .iter()
            .map(|word| {
                let mut chars = word.chars();
                match chars.next() {
                    Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                    None => String::new(),
                }
            })
            .collect()
    }
}

/// Splits a text of letters, digits, `-` and `_` into lower-case words.
fn split_words(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    for (index, &c) in chars.iter().enumerate() {
        if c == '-' || c == '_' {
            flush(&mut words, &mut current);
            continue;
        }
        let previous = index.checked_sub(1).and_then(|i| chars.get(i)).copied();
        let next = chars.get(index + 1).copied();
        if c.is_ascii_uppercase() {
            // `catToys`: lower case or digit, then upper case. `HTTPServer`: upper case run, then `Se`.
            let after_lower =
                previous.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit());
            let ends_run = previous.is_some_and(|p| p.is_ascii_uppercase())
                && next.is_some_and(|n| n.is_ascii_lowercase());
            if after_lower || ends_run {
                flush(&mut words, &mut current);
            }
        }
        current.push(c.to_ascii_lowercase());
    }
    flush(&mut words, &mut current);
    words
}

/// Moves a finished word from `current` to `words`.
fn flush(words: &mut Vec<String>, current: &mut String) {
    if !current.is_empty() {
        words.push(std::mem::take(current));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CN1-a: four spellings of one name give one set of names, and digits work.
    #[test]
    fn cn1_a_spellings_are_one_name() {
        for text in ["cat-toys", "cat_toys", "catToys", "CatToys"] {
            let name = Name::parse(text).unwrap();
            assert_eq!(name.snake(), "cat_toys", "{text}");
            assert_eq!(name.kebab(), "cat-toys", "{text}");
            assert_eq!(name.pascal(), "CatToys", "{text}");
        }
        let name = Name::parse("cats2").unwrap();
        assert_eq!(
            (name.snake(), name.pascal()),
            ("cats2".into(), "Cats2".into())
        );
        let name = Name::parse("HTTPServer").unwrap();
        assert_eq!(name.snake(), "http_server");
    }

    /// CN1-b: text that is not a name is refused, and the message says why.
    #[test]
    fn cn1_b_refuses_everything_else() {
        for text in [
            "", "2cats", "-x", "_x", "../x", "a/b", "é", "a b", "a.b", "..",
        ] {
            let error = Name::parse(text).unwrap_err();
            assert!(error.contains("is not a name"), "{text}: {error}");
            assert!(error.contains("starting with a letter"), "{text}: {error}");
        }
        assert_eq!(
            Name::parse("../x").unwrap_err(),
            "`../x` is not a name. Use letters, digits, `-` and `_`, starting with a letter"
        );
    }

    /// CN2-a: keywords are refused, and for packages the crates that would shadow a dependency as well.
    #[test]
    fn cn2_a_refuses_keywords_and_reserved_crates() {
        for text in [
            "async", "Self", "self", "crate", "mod", "gen", "try", "Type",
        ] {
            assert!(Name::parse(text).is_err(), "{text}");
        }
        for text in [
            "test",
            "core",
            "std",
            "alloc",
            "pravel",
            "Tokio",
            "tracing-subscriber",
            "pravel_testing",
        ] {
            assert!(Name::parse(text).is_ok(), "{text} is fine for a module");
            assert!(Name::parse_package(text).is_err(), "{text}");
        }
        assert!(Name::parse_package("my-app").is_ok());
    }
}
