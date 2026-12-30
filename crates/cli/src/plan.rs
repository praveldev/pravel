//! What a command creates and changes, computed in memory first and written in one go (rule CG2).

use std::{
    fs::{self, OpenOptions},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

/// What is at a path, as a command saw it when it decided to replace it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Before {
    /// Nothing.
    Nothing,
    /// A file with this content.
    File(Vec<u8>),
    /// A link to this place.
    Link(PathBuf),
}

impl Before {
    /// Tells whether `path` is still as it was. What cannot be read is not.
    fn holds(&self, path: &Path) -> bool {
        match (self, path.symlink_metadata()) {
            (Self::Nothing, Err(error)) => error.kind() == ErrorKind::NotFound,
            (Self::File(bytes), Ok(found)) => {
                !found.file_type().is_symlink() && fs::read(path).is_ok_and(|read| read == *bytes)
            }
            (Self::Link(target), Ok(_)) => fs::read_link(path).is_ok_and(|read| read == *target),
            _ => false,
        }
    }
}

/// A file that is written last, if it is still as the command saw it.
#[derive(Debug)]
struct Put {
    /// Where.
    path: PathBuf,
    /// What has to be there.
    before: Before,
    /// The new content.
    content: Vec<u8>,
    /// The name under which what was there stays, which must be free.
    keep: Option<PathBuf>,
}

/// What a write says when the file is not what the command decided on.
const CHANGED: &str = "it changed while pravel was working";

/// The files a command creates and changes, relative to a folder.
#[derive(Debug, Default)]
pub struct Plan {
    /// New files and their content.
    creates: Vec<(PathBuf, Vec<u8>)>,
    /// Existing files and their new content.
    edits: Vec<(PathBuf, String)>,
    /// Files written last and in order, each through a temporary file.
    puts: Vec<Put>,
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

    /// Plans to create or replace a file so that it is never seen half written. It is written only if it is still
    /// `before`. These are written after everything else, in the order they were planned, so a file that describes the
    /// others can come last.
    pub fn put(&mut self, path: impl Into<PathBuf>, before: Before, content: impl Into<Vec<u8>>) {
        self.puts.push(Put {
            path: path.into(),
            before,
            content: content.into(),
            keep: None,
        });
    }

    /// Plans as [`Plan::put`] does, and keeps what was there under the name `old`, which must be free. The name is
    /// taken in one step, so another run cannot take it in between, and the file is never missing.
    pub fn put_keeping(
        &mut self,
        path: impl Into<PathBuf>,
        before: Before,
        content: impl Into<Vec<u8>>,
        old: impl Into<PathBuf>,
    ) {
        self.put(path, before, content);
        if let Some(put) = self.puts.last_mut() {
            put.keep = Some(old.into());
        }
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

    /// Writes everything below `root`. Fails without writing when a file to create or a name to keep a file under
    /// exists. New files are opened with `create_new`, then the edited files are replaced through a temporary file,
    /// then the files of [`Plan::put`] are written. When a step fails, what was done so far is undone, and the message
    /// says whether that worked. Returns what was done, which a caller can still undo.
    pub fn apply(&self, root: &Path) -> Result<Done, String> {
        let kept = self.puts.iter().filter_map(|put| put.keep.as_ref());
        for path in self.creates.iter().map(|(path, _)| path).chain(kept) {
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
            Err(error) if done.is_empty() => Err(format!("{error}. Nothing was changed")),
            Err(error) => {
                let failed: Vec<String> = done
                    .undo()
                    .iter()
                    .map(|path| shown(path.strip_prefix(root).unwrap_or(path)))
                    .collect();
                Err(match failed.is_empty() {
                    true => format!("{error}. The files written before it were put back"),
                    false => format!("{error}. Not put back: {}", failed.join(", ")),
                })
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
            create_folders(&root.join(path), done)?;
        }
        for (path, content) in &self.creates {
            let full = root.join(path);
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&full)
                .map_err(|error| format!("cannot create `{}`: {error}", shown(path)))?;
            done.files.push((full, None));
            file.write_all(content)
                .map_err(|error| format!("cannot write `{}`: {error}", shown(path)))?;
        }
        for ((path, content), (full, original)) in self.edits.iter().zip(originals) {
            replace(full, content.as_bytes(), None)
                .map_err(|error| format!("cannot write `{}`: {error}", shown(path)))?;
            done.edited
                .push((full.clone(), original.clone(), content.clone().into_bytes()));
        }
        for put in &self.puts {
            put.write(root, done)?;
        }
        Ok(())
    }
}

impl Put {
    /// Writes the file below `root`, recording each step in `done`.
    fn write(&self, root: &Path, done: &mut Done) -> Result<(), String> {
        let full = root.join(&self.path);
        let failed =
            |error: std::io::Error| format!("cannot write `{}`: {error}", shown(&self.path));
        let changed = || format!("cannot write `{}`: {CHANGED}", shown(&self.path));
        create_folders(&full, done)?;
        if !self.before.holds(&full) {
            return Err(changed());
        }
        if let Some(old) = &self.keep {
            let aside = root.join(old);
            let claimed = match &self.before {
                Before::File(bytes) => create_whole(&aside, bytes),
                // A second name for the link itself: it fails when the name is taken.
                Before::Link(_) => fs::hard_link(&full, &aside),
                Before::Nothing => return Err(changed()),
            };
            claimed.map_err(|error| format!("cannot create `{}`: {error}", shown(old)))?;
            done.kept.push(Kept {
                path: full.clone(),
                old: aside,
                before: self.before.clone(),
                written: self.content.clone(),
            });
        }
        match &self.before {
            Before::Nothing => create_whole(&full, &self.content).map_err(failed)?,
            before => replace(&full, &self.content, Some(before)).map_err(failed)?,
        }
        match (&self.keep, &self.before) {
            (None, Before::Nothing) => done.files.push((full, Some(self.content.clone()))),
            (None, Before::File(bytes)) => {
                done.edited
                    .push((full, bytes.clone(), self.content.clone()));
            }
            // A link is replaced only with a name to keep it under.
            (None, Before::Link(_)) | (Some(_), _) => {}
        }
        Ok(())
    }
}

/// Writes `content` to a temporary file next to `path` and returns where. The name holds the number of this process, so
/// two runs do not share it.
fn write_temporary(path: &Path, content: &[u8]) -> std::io::Result<PathBuf> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temporary = path.with_file_name(format!(".{name}.{}.pravel-tmp", std::process::id()));
    remove(&temporary).ok();
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    if let Err(error) = file.write_all(content) {
        drop(file);
        remove(&temporary).ok();
        return Err(error);
    }
    Ok(temporary)
}

/// Removes a file, also a read-only one, which Windows does not remove as it is.
fn remove(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    if let Ok(found) = path.symlink_metadata()
        && found.permissions().readonly()
    {
        let mut permissions = found.permissions();
        // This is Windows only, where the flag does not open the file to everybody as it would on Unix.
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions)?;
    }
    fs::remove_file(path)
}

/// Creates `path`, which must not exist, so that it is never seen half written: the content gets its name through a
/// hard link, which fails when the name is taken. A file system without hard links gets a plain `create_new`.
fn create_whole(path: &Path, content: &[u8]) -> std::io::Result<()> {
    let temporary = write_temporary(path, content)?;
    let linked = fs::hard_link(&temporary, path);
    remove(&temporary).ok();
    match linked {
        Err(error) if error.kind() != ErrorKind::AlreadyExists => OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?
            .write_all(content),
        other => other,
    }
}

/// Creates the folders that `file` is in and that are missing, recording each in `done`.
fn create_folders(file: &Path, done: &mut Done) -> Result<(), String> {
    let mut missing: Vec<PathBuf> = file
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
    Ok(())
}

/// A file that was replaced while what it held stayed under another name.
#[derive(Debug)]
struct Kept {
    /// The file.
    path: PathBuf,
    /// The other name.
    old: PathBuf,
    /// What the file was.
    before: Before,
    /// What was written over it.
    written: Vec<u8>,
}

/// What `apply` has done so far, to undo it.
#[derive(Debug, Default)]
pub struct Done {
    /// Folders created, outermost first.
    folders: Vec<PathBuf>,
    /// Files created, each with the content it must still have to be removed, or `None` for any.
    files: Vec<(PathBuf, Option<Vec<u8>>)>,
    /// Files replaced, with their old content and the new one.
    edited: Vec<(PathBuf, Vec<u8>, Vec<u8>)>,
    /// Files replaced whose old self has another name.
    kept: Vec<Kept>,
}

impl Done {
    /// Tells whether nothing was done.
    fn is_empty(&self) -> bool {
        self.folders.is_empty()
            && self.files.is_empty()
            && self.edited.is_empty()
            && self.kept.is_empty()
    }

    /// Puts everything back as it was, and returns the files that could not be: those that somebody else changed in
    /// the meantime, and those that the system would not write.
    pub fn undo(self) -> Vec<PathBuf> {
        let mut failed = Vec::new();
        for (path, original, written) in self.edited {
            let holds = |bytes: &[u8]| fs::read(&path).is_ok_and(|read| read == bytes);
            if !holds(&original) && !(holds(&written) && replace(&path, &original, None).is_ok()) {
                failed.push(path);
            }
        }
        for kept in self.kept {
            let ours = fs::read(&kept.path).is_ok_and(|read| read == kept.written);
            let back = match kept.before.holds(&kept.path) {
                true => remove(&kept.old).is_ok(),
                false => ours && fs::rename(&kept.old, &kept.path).is_ok(),
            };
            if !back {
                failed.push(kept.path);
            }
        }
        for (path, written) in self.files {
            let ours = written.is_none_or(|w| fs::read(&path).is_ok_and(|read| read == w));
            if !(ours && remove(&path).is_ok()) && path.symlink_metadata().is_ok() {
                failed.push(path);
            }
        }
        for folder in self.folders.into_iter().rev() {
            fs::remove_dir(folder).ok();
        }
        failed
    }
}

/// Replaces `path` by writing a temporary file next to it and renaming it, so that the file is never seen half written.
/// Keeps its permissions. With `before`, fails when the file is no longer that.
fn replace(path: &Path, content: &[u8], before: Option<&Before>) -> std::io::Result<()> {
    let temporary = write_temporary(path, content)?;
    let result = (|| {
        match fs::metadata(path) {
            Ok(old) => fs::set_permissions(&temporary, old.permissions())?,
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        // As late as it can be: what comes between this and the rename is lost.
        if before.is_some_and(|before| !before.holds(path)) {
            return Err(std::io::Error::other(CHANGED));
        }
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        remove(&temporary).ok();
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

    /// Returns the names in the folder, in order.
    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// Returns the plan of an update with `--force`: a changed skill, a new one and the record.
    fn forced() -> Plan {
        let mut plan = Plan::default();
        plan.put_keeping("a.md", Before::File(b"mine".to_vec()), "new", "a.md.old");
        plan.put("b/c.md", Before::Nothing, "c");
        plan.put("record", Before::File(b"old record".to_vec()), "new record");
        plan
    }

    /// Writes the files that [`forced`] expects.
    fn before_forced(folder: &Path) {
        fs::write(folder.join("a.md"), "mine").unwrap();
        fs::write(folder.join("record"), "old record").unwrap();
    }

    /// SK4: the text of the user stays under the other name, and no temporary file is left.
    #[test]
    fn sk4_keeps_what_was_there() {
        let scratch = Scratch::new("keep");
        before_forced(&scratch.0);
        forced().apply(&scratch.0).unwrap();
        let read = |name: &str| fs::read_to_string(scratch.0.join(name)).unwrap();
        assert_eq!(read("a.md"), "new");
        assert_eq!(read("a.md.old"), "mine");
        assert_eq!(read("b/c.md"), "c");
        assert_eq!(read("record"), "new record");
        assert_eq!(names(&scratch.0), ["a.md", "a.md.old", "b", "record"]);
        let error = forced().apply(&scratch.0).unwrap_err();
        assert_eq!(error, "`a.md.old` already exists. Nothing was changed");
    }

    /// SK4: a name that was taken after the look, as by a second run, is not written over, and the file stays.
    #[test]
    fn sk4_a_name_taken_in_the_meantime() {
        let scratch = Scratch::new("taken");
        before_forced(&scratch.0);
        fs::write(scratch.0.join("a.md.old"), "of the other run").unwrap();
        let mut done = Done::default();
        let error = forced().write_all(&scratch.0, &[], &mut done).unwrap_err();
        assert!(error.starts_with("cannot create `a.md.old`: "), "{error}");
        assert!(done.undo().is_empty());
        let read = |name: &str| fs::read_to_string(scratch.0.join(name)).unwrap();
        assert_eq!(read("a.md"), "mine");
        assert_eq!(read("a.md.old"), "of the other run");
        assert_eq!(names(&scratch.0), ["a.md", "a.md.old", "record"]);
    }

    /// SK1: a file that appeared, or changed, after the look is not written over, and what was done is undone.
    #[test]
    fn sk1_a_file_that_changed_in_the_meantime() {
        for (name, content) in [("b/c.md", "appeared"), ("record", "of another run")] {
            let scratch = Scratch::new("changed");
            before_forced(&scratch.0);
            fs::create_dir_all(scratch.0.join("b")).unwrap();
            fs::write(scratch.0.join(name), content).unwrap();
            let error = forced().apply(&scratch.0).unwrap_err();
            assert_eq!(
                error,
                format!(
                    "cannot write `{name}`: {CHANGED}. The files written before it were put back"
                )
            );
            let read = |name: &str| fs::read_to_string(scratch.0.join(name)).unwrap();
            assert_eq!(read(name), content);
            assert_eq!(read("a.md"), "mine");
            assert!(!scratch.0.join("a.md.old").exists());
        }
    }

    /// SK1: when the last write fails, every file and the record are as before.
    #[test]
    fn sk1_a_failed_write_puts_everything_back() {
        let scratch = Scratch::new("back");
        before_forced(&scratch.0);
        fs::write(scratch.0.join("u.md"), "old").unwrap();
        let mut plan = Plan::default();
        plan.put("u.md", Before::File(b"old".to_vec()), "updated");
        plan.puts.extend(forced().puts);
        plan.put("a.md/below", Before::Nothing, "cannot be");
        let error = plan.apply(&scratch.0).unwrap_err();
        assert!(error.starts_with("cannot "), "{error}");
        assert!(error.ends_with("were put back"), "{error}");
        let read = |name: &str| fs::read_to_string(scratch.0.join(name)).unwrap();
        assert_eq!(read("u.md"), "old");
        assert_eq!(read("a.md"), "mine");
        assert_eq!(read("record"), "old record");
        assert_eq!(names(&scratch.0), ["a.md", "record", "u.md"]);
    }

    /// A read-only file is written whole or not at all, and no temporary file stays either way.
    #[test]
    fn sk1_a_read_only_file_leaves_no_temporary_file() {
        let scratch = Scratch::new("readonly");
        let file = scratch.0.join("a.md");
        fs::write(&file, "old").unwrap();
        let mut permissions = fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&file, permissions).unwrap();
        let mut plan = Plan::default();
        plan.put("a.md", Before::File(b"old".to_vec()), "new");
        let written = plan.apply(&scratch.0).is_ok();
        let expected = if written { "new" } else { "old" };
        assert_eq!(fs::read_to_string(&file).unwrap(), expected);
        assert_eq!(names(&scratch.0), ["a.md"]);
        remove(&file).unwrap();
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
