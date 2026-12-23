//! Additions to a `Cargo.toml`, made in the text so that what the user wrote stays as it is (section 6.1 of the design
//! of `pravel-app`). It reads tables and keys, not every form TOML allows.

/// A table of a manifest; the part before the first header is one without a name.
#[derive(Debug, Default)]
struct Table {
    /// The name between the brackets, without spaces.
    name: String,
    /// The lines of its body, without comments at their end.
    lines: Vec<String>,
    /// The index of the line after its last line that says something.
    end: usize,
}

impl Table {
    /// Returns the text after `=` of the key `key`, with the lines that continue it.
    fn value(&self, key: &str) -> Option<String> {
        let at = self
            .lines
            .iter()
            .position(|line| key_of(line).is_some_and(|found| found == key))?;
        let mut rest = self.lines.iter().skip(at);
        let first = rest.next()?.split_once('=')?.1.to_owned();
        let mut open = 0;
        scan(&first, &mut open, &mut None);
        // A line inside brackets continues the value, whatever it looks like.
        let more = rest.take_while(|line| {
            let continued = open > 0 || key_of(line).is_none();
            scan(line, &mut open, &mut None);
            continued
        });
        Some(more.fold(first, |text, line| text + line))
    }
}

/// Returns the first part of the key a line sets, without quotes.
fn key_of(line: &str) -> Option<&str> {
    let (key, _) = line.split_once('=')?;
    let key = key.split('.').next()?.trim().trim_matches(['"', '\'']);
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    Some(key).filter(|key| !key.is_empty() && key.chars().all(plain))
}

/// Follows one line: returns it without its comment and updates how deep the brackets are. A string of several lines
/// that is open at the end stays in `quote`.
fn scan(line: &str, depth: &mut usize, quote: &mut Option<&'static str>) -> String {
    let mut code = String::new();
    let mut rest = line;
    while let Some(next) = rest.chars().next() {
        let mut taken = next.len_utf8();
        if let Some(open) = *quote {
            if rest.starts_with(open) {
                *quote = None;
                taken = open.len();
            } else if next == '\\' && open.starts_with('"') {
                taken += rest.chars().nth(1).map_or(0, char::len_utf8);
            }
        } else if next == '#' {
            break;
        } else if let Some(open) = ["\"\"\"", "'''", "\"", "'"]
            .into_iter()
            .find(|open| rest.starts_with(open))
        {
            *quote = Some(open);
            taken = open.len();
        } else if matches!(next, '[' | '{') {
            *depth += 1;
        } else if matches!(next, ']' | '}') {
            *depth = depth.saturating_sub(1);
        }
        let (now, later) = rest.split_at_checked(taken).unwrap_or((rest, ""));
        code.push_str(now);
        rest = later;
    }
    // A string of one line ends with its line, whatever is wrong with it.
    if quote.is_some_and(|open| open.len() == 1) {
        *quote = None;
    }
    code
}

/// Splits a manifest into its tables.
fn tables(text: &str) -> Vec<Table> {
    let mut tables = vec![Table::default()];
    let (mut depth, mut quote) = (0, None);
    for (at, line) in text.lines().enumerate() {
        let top = depth == 0 && quote.is_none();
        let code = scan(line, &mut depth, &mut quote);
        let code = code.trim();
        if top && code.starts_with('[') && code.ends_with(']') {
            tables.push(Table {
                name: code.replace(['[', ']', ' '], ""),
                lines: Vec::new(),
                end: at + 1,
            });
        } else if let Some(table) = tables.last_mut()
            && !code.is_empty()
        {
            table.lines.push(code.to_owned());
            table.end = at + 1;
        }
    }
    tables
}

/// The text of a manifest that is being changed.
#[derive(Debug)]
pub struct Manifest {
    /// The text as it is now.
    text: String,
    /// The line end of the file.
    eol: &'static str,
}

impl Manifest {
    /// Starts from the text of a `Cargo.toml`.
    pub fn new(text: &str) -> Self {
        let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
        Self {
            text: text.to_owned(),
            eol,
        }
    }

    /// Returns the text with the additions.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Tells whether `[dependencies]` or a table of one dependency names `name`, and whether it is optional there.
    pub fn dependency(&self, name: &str) -> Option<bool> {
        self.dependency_of("dependencies", name)
    }

    /// Like [`dependency`](Self::dependency), in the table of dependencies called `kind`.
    pub fn dependency_of(&self, kind: &str, name: &str) -> Option<bool> {
        let tables = tables(&self.text);
        let own = format!("{kind}.{name}");
        let listed = tables
            .iter()
            .find(|table| table.name == kind)
            .and_then(|table| table.value(name));
        let optional = |text: &str| text.replace(' ', "").contains("optional=true");
        if let Some(value) = listed {
            return Some(optional(&value));
        }
        let table = tables.iter().find(|table| table.name == own)?;
        Some(table.lines.iter().any(|line| optional(line)))
    }

    /// Tells whether the manifest declares features in any form.
    pub fn has_features(&self) -> bool {
        tables(&self.text).iter().any(|table| {
            table.name == "features"
                || table.name.starts_with("features.")
                || (table.name.is_empty()
                    && table.lines.iter().any(|l| key_of(l) == Some("features")))
        })
    }

    /// Returns the value of a feature in `[features]`.
    pub fn feature(&self, name: &str) -> Option<String> {
        tables(&self.text)
            .iter()
            .find(|table| table.name == "features")?
            .value(name)
    }

    /// Returns, for each `[[bin]]`, the value of its `required-features`. An inline `bin = [..]` counts as one, with
    /// the whole array as its value when it names `required-features`.
    pub fn bins(&self) -> Vec<Option<String>> {
        let tables = tables(&self.text);
        let inline = tables
            .iter()
            .find(|table| table.name.is_empty())
            .and_then(|table| table.value("bin"))
            .map(|array| Some(array).filter(|array| array.contains("required-features")));
        tables
            .iter()
            .filter(|table| table.name == "bin")
            .map(|table| table.value("required-features"))
            .chain(inline)
            .collect()
    }

    /// Puts lines at the end of the table `name`, or writes the table at the end of the file when there is none.
    pub fn add(&mut self, name: &str, lines: &[String]) {
        let found = tables(&self.text)
            .into_iter()
            .find(|table| table.name == name);
        match found {
            Some(table) => {
                let mut all: Vec<&str> = self.text.lines().collect();
                let at = table.end.min(all.len());
                all.splice(at..at, lines.iter().map(String::as_str));
                self.text = all.join(self.eol) + self.eol;
            }
            None => self.append(&format!("[{name}]"), lines),
        }
    }

    /// Writes a table with this header at the end of the file, after a blank line.
    pub fn append(&mut self, header: &str, lines: &[String]) {
        let kept = self.text.trim_end().len();
        self.text.truncate(kept);
        if !self.text.is_empty() {
            self.text.push_str(self.eol);
            self.text.push_str(self.eol);
        }
        for line in std::iter::once(header).chain(lines.iter().map(String::as_str)) {
            self.text.push_str(line);
            self.text.push_str(self.eol);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines go to the end of their table, before the blank lines and comments of the next one; a missing table is
    /// written at the end; the line ends stay.
    #[test]
    fn lines_go_into_their_table() {
        let line = |text: &str| vec![text.to_owned()];
        let mut manifest = Manifest::new(
            "[dependencies]\nserde = \"1\" # [x]\n\n# about dev\n[dev-dependencies]\n",
        );
        manifest.add("dependencies", &line("tauri = \"2\""));
        manifest.add("build-dependencies", &line("tauri-build = \"2\""));
        assert_eq!(
            manifest.text(),
            "[dependencies]\nserde = \"1\" # [x]\ntauri = \"2\"\n\n# about dev\n[dev-dependencies]\n\n\
             [build-dependencies]\ntauri-build = \"2\"\n"
        );
        let mut crlf = Manifest::new("[dependencies]\r\n");
        crlf.add("dependencies", &line("a = \"1\""));
        assert_eq!(crlf.text(), "[dependencies]\r\na = \"1\"\r\n");
    }

    /// Dependencies, features and binaries are found in the forms people write, and not in strings or comments.
    #[test]
    fn what_is_there_is_found() {
        let manifest = Manifest::new(
            "[package]\ndescription = \"\"\"\n[features]\n\"\"\"\n[dependencies]\n\
             tauri = { version = \"2\", optional = true }\n[dependencies.pravel-app]\nversion = \"1\"\n\
             [features]\ndefault = [\n  \"desktop\",\n]\ndesktop = []\n[[bin]]\nname = \"a\"\n\
             required-features = [\"desktop\"]\n",
        );
        assert_eq!(manifest.dependency("tauri"), Some(true));
        assert_eq!(manifest.dependency("pravel-app"), Some(false));
        assert_eq!(manifest.dependency("serde"), None);
        assert!(manifest.has_features());
        assert!(manifest.feature("default").unwrap().contains("\"desktop\""));
        assert!(manifest.bins()[0].as_deref().unwrap().contains("desktop"));
        assert!(!Manifest::new("# [features]\n[package]\n").has_features());
        let inline = Manifest::new(
            "bin = [\n  { name = \"a\", path = \"src/main.rs\" },\n]\n# tauri-build\n[build-dependencies]\n",
        );
        assert_eq!(inline.bins(), [None]);
        assert_eq!(
            inline.dependency_of("build-dependencies", "tauri-build"),
            None
        );
    }
}
