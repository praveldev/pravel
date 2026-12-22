//! A new application inside a workspace that does not know it (rule CP6).

use std::{fs, path::Path};

/// Returns the quoted strings of the list `key = [..]` in the text of a workspace manifest, from the table
/// `[workspace]` on. Reads what Cargo writes by hand in the usual way, not every form TOML allows.
fn list(text: &str, key: &str) -> Vec<String> {
    let Some(table) = text.find("[workspace") else {
        return Vec::new();
    };
    let section = &text[table..];
    let Some(start) = section.lines().position(|line| {
        let line = line.trim_start();
        line.starts_with(key) && line[key.len()..].trim_start().starts_with('=')
    }) else {
        return Vec::new();
    };
    let rest: Vec<&str> = section.lines().skip(start).collect();
    let rest = rest.join("\n");
    let Some(open) = rest.find('[') else {
        return Vec::new();
    };
    let body = &rest[open + 1..];
    let body = body.split(']').next().unwrap_or_default();
    body.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

/// Tells whether a member pattern of a workspace covers the folder `relative` (separated by `/`): the same path, or a
/// pattern ending in `/*` for a folder directly below.
fn covers(pattern: &str, relative: &str) -> bool {
    let pattern = pattern.trim_start_matches("./").trim_end_matches('/');
    match pattern.strip_suffix("/*") {
        Some(parent) => relative
            .strip_prefix(parent)
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|name| !name.is_empty() && !name.contains('/')),
        None => pattern == relative || (pattern == "*" && !relative.contains('/')),
    }
}

/// Looks for the nearest workspace above `target`, as Cargo does. When it does not take `target` in, returns a line
/// that says so and what to add.
pub fn outside(target: &Path) -> Option<String> {
    for folder in target.ancestors().skip(1) {
        let manifest = folder.join("Cargo.toml");
        let Ok(text) = fs::read_to_string(&manifest) else {
            continue;
        };
        if !text
            .lines()
            .any(|line| line.trim_start().starts_with("[workspace"))
        {
            continue;
        }
        let relative = target.strip_prefix(folder).ok()?;
        let relative = relative.to_string_lossy().replace('\\', "/");
        let taken = list(&text, "members")
            .iter()
            .any(|member| covers(member, &relative));
        let excluded = list(&text, "exclude")
            .iter()
            .any(|member| covers(member, &relative));
        if taken && !excluded {
            return None;
        }
        let name = target.file_name()?.to_string_lossy();
        return Some(format!(
            "`{name}` is inside the workspace of `{}`, which does not list it. Add \"{relative}\" to `members` there, or an empty `[workspace]` table to `{name}/Cargo.toml`",
            manifest.display()
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of a test, removed at the end.
    struct Folder(std::path::PathBuf);

    impl Folder {
        /// Creates a folder with a workspace manifest `manifest` (none for an empty text).
        fn new(test: &str, manifest: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("pravel-workspace-{test}-{}", std::process::id()));
            fs::remove_dir_all(&path).ok();
            fs::create_dir_all(path.join("crates")).unwrap();
            if !manifest.is_empty() {
                fs::write(path.join("Cargo.toml"), manifest).unwrap();
            }
            Self(path)
        }
    }

    impl Drop for Folder {
        /// Removes the folder.
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    /// CP6: a workspace that lists the folder, by name or by a pattern, is no problem; one that does not, or that
    /// excludes it, gets a line that says what to add; no workspace at all is no problem either.
    #[test]
    fn cp6_a_the_workspace_above() {
        let listed = Folder::new(
            "listed",
            "[workspace]\nmembers = [\"crates/*\", \"tools/one\"]\n",
        );
        assert_eq!(outside(&listed.0.join("crates/app")), None);
        assert_eq!(outside(&listed.0.join("tools/one")), None);
        let note = outside(&listed.0.join("app")).unwrap();
        assert!(
            note.starts_with("`app` is inside the workspace of `"),
            "{note}"
        );
        assert!(note.contains(
            "Add \"app\" to `members` there, or an empty `[workspace]` table to `app/Cargo.toml`"
        ));
        assert!(outside(&listed.0.join("crates/deep/app")).is_some());
        let multi = Folder::new(
            "multi",
            "[workspace]\nresolver = \"3\"\nmembers = [\n  \"a\",\n  \"b\",\n]\nexclude = [\"b\"]\n",
        );
        assert_eq!(outside(&multi.0.join("a")), None);
        assert!(outside(&multi.0.join("b")).is_some());
        let package = Folder::new("package", "[package]\nname = \"x\"\n");
        assert_eq!(outside(&package.0.join("app")), None);
        let bare = Folder::new("bare", "[workspace]\n");
        assert!(outside(&bare.0.join("app")).is_some());
        let none = Folder::new("none", "");
        assert_eq!(outside(&none.0.join("app")), None);
    }
}
