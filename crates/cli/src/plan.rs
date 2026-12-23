//! What a command creates and changes, computed in memory first and written in one go (rule CG2).

use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

/// The files a command creates and changes, relative to a folder.
#[derive(Debug, Default)]
pub struct Plan {
    /// New files and their content.
    creates: Vec<(PathBuf, Vec<u8>)>,
    /// Existing files and their new content.
    edits: Vec<(PathBuf, String)>,
    /// Things the user has to do by hand, printed after the command ran.
    notes: Vec<String>,
}

impl Plan {
    /// Plans a new file, of text or of bytes.
    pub fn create(&mut self, path: impl Into<PathBuf>, content: impl Into<Vec<u8>>) {
        self.creates.push((path.into(), content.into()));
    }

    /// Plans the new content of an existing file.
    pub fn edit(&mut self, path: impl Into<PathBuf>, content: String) {
        self.edits.push((path.into(), content));
    }

    /// Adds a text for the user, printed after the files.
    pub fn note(&mut self, note: String) {
        self.notes.push(note);
    }

    /// The files to create.
    pub fn creates(&self) -> &[(PathBuf, Vec<u8>)] {
        &self.creates
    }

    /// The files to change.
    pub fn edits(&self) -> &[(PathBuf, String)] {
        &self.edits
    }

    /// The texts for the user.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// Writes everything below `root`. Fails without writing when a file to create exists. New files are opened
    /// with `create_new`, then the edited files are replaced through a temporary file. When a step fails, what was
    /// done so far is undone. Returns what was done, which a caller can still undo.
    pub fn apply(&self, root: &Path) -> Result<Done, String> {
        for (path, _) in &self.creates {
            if root.join(path).symlink_metadata().is_ok() {
                return Err(format!(
                    "`{}` already exists. Nothing was changed",
                    shown(path)
                ));
            }
        }
        let mut originals = Vec::new();
        for (path, _) in &self.edits {
            let full = root.join(path);
            let bytes = fs::read(&full).map_err(|error| {
                format!(
                    "cannot read `{}`: {error}. Nothing was changed",
                    shown(path)
                )
            })?;
            originals.push((full, bytes));
        }
        let mut done = Done::default();
        match self.write_all(root, &originals, &mut done) {
            Ok(()) => Ok(done),
            Err(error) => {
                done.undo();
                Err(error)
            }
        }
    }

    /// Creates the folders and files, then replaces the edited files, recording each step in `done`.
    fn write_all(
        &self,
        root: &Path,
        originals: &[(PathBuf, Vec<u8>)],
        done: &mut Done,
    ) -> Result<(), String> {
        for (path, _) in &self.creates {
            let mut missing: Vec<PathBuf> = root
                .join(path)
                .ancestors()
                .skip(1)
                .take_while(|folder| !folder.exists())
                .map(Path::to_path_buf)
                .collect();
            missing.reverse();
            for folder in missing {
                if folder.exists() {
                    continue;
                }
                fs::create_dir(&folder)
                    .map_err(|error| format!("cannot create `{}`: {error}", folder.display()))?;
                done.folders.push(folder);
            }
        }
        for (path, content) in &self.creates {
            let full = root.join(path);
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&full)
                .map_err(|error| format!("cannot create `{}`: {error}", shown(path)))?;
            done.files.push(full);
            file.write_all(content)
                .map_err(|error| format!("cannot write `{}`: {error}", shown(path)))?;
        }
        for ((path, content), (full, original)) in self.edits.iter().zip(originals) {
            replace(full, content.as_bytes())
                .map_err(|error| format!("cannot write `{}`: {error}", shown(path)))?;
            done.edited.push((full.clone(), original.clone()));
        }
        Ok(())
    }
}

/// What `apply` has done so far, to undo it.
#[derive(Debug, Default)]
pub struct Done {
    /// Folders created, outermost first.
    folders: Vec<PathBuf>,
    /// Files created.
    files: Vec<PathBuf>,
    /// Files replaced, with their old content.
    edited: Vec<(PathBuf, Vec<u8>)>,
}

impl Done {
    /// Puts everything back as it was. Errors are ignored: there is nobody left to tell.
    pub fn undo(self) {
        for (path, original) in self.edited {
            replace(&path, &original).ok();
        }
        for path in self.files {
            fs::remove_file(path).ok();
        }
        for folder in self.folders.into_iter().rev() {
            fs::remove_dir(folder).ok();
        }
    }
}

/// Replaces the content of `path` by writing a temporary file next to it and renaming it, so that the file is
/// never seen half written. Keeps the permissions.
fn replace(path: &Path, content: &[u8]) -> std::io::Result<()> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temporary = path.with_file_name(format!(".{name}.pravel-tmp"));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(content)?;
        drop(file);
        fs::set_permissions(&temporary, fs::metadata(path)?.permissions())?;
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        fs::remove_file(&temporary).ok();
    }
    result
}

/// A path as it is shown to the user, with `/` on every system.
pub fn shown(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder below the temporary directory that is removed when the test ends.
    struct Scratch(PathBuf);

    impl Scratch {
        /// Creates an empty folder of the given name.
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("pravel-cli-plan-{}-{name}", std::process::id()));
            fs::remove_dir_all(&path).ok();
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        /// Removes the folder.
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    /// CG2-a: nothing is written when one file to create exists.
    #[test]
    fn cg2_a_existing_file_stops_everything() {
        let scratch = Scratch::new("existing");
        fs::write(scratch.0.join("old.rs"), "old").unwrap();
        fs::write(scratch.0.join("edit.rs"), "before").unwrap();
        let mut plan = Plan::default();
        plan.create("new/a.rs", "a".to_owned());
        plan.create("old.rs", "new".to_owned());
        plan.edit("edit.rs", "after".to_owned());
        let error = plan.apply(&scratch.0).unwrap_err();
        assert_eq!(error, "`old.rs` already exists. Nothing was changed");
        assert_eq!(fs::read_to_string(scratch.0.join("old.rs")).unwrap(), "old");
        assert_eq!(
            fs::read_to_string(scratch.0.join("edit.rs")).unwrap(),
            "before"
        );
        assert!(!scratch.0.join("new").exists());
    }

    /// CG2-a: files are created with their folders and edits replace content; no temporary file is left.
    #[test]
    fn cg2_a_writes_creates_and_edits() {
        let scratch = Scratch::new("writes");
        fs::write(scratch.0.join("edit.rs"), "before").unwrap();
        let mut plan = Plan::default();
        plan.create("a/b/c.rs", "c".to_owned());
        plan.edit("edit.rs", "after".to_owned());
        plan.apply(&scratch.0).unwrap();
        assert_eq!(fs::read_to_string(scratch.0.join("a/b/c.rs")).unwrap(), "c");
        assert_eq!(
            fs::read_to_string(scratch.0.join("edit.rs")).unwrap(),
            "after"
        );
        let names: Vec<_> = fs::read_dir(&scratch.0)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
    }

    /// CG2-a: a failure halfway undoes the files and folders that were created.
    #[test]
    fn cg2_a_failure_undoes_what_was_done() {
        let scratch = Scratch::new("undo");
        let mut plan = Plan::default();
        plan.create("x/one.rs", "1".to_owned());
        plan.create("x/one.rs/two.rs", "2".to_owned());
        assert!(plan.apply(&scratch.0).is_err());
        assert!(!scratch.0.join("x").exists());
        let mut plan = Plan::default();
        plan.edit("missing.rs", "x".to_owned());
        assert!(
            plan.apply(&scratch.0)
                .unwrap_err()
                .contains("Nothing was changed")
        );
    }
}
