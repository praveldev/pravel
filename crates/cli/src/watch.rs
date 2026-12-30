//! Watching the files of a project by polling their modification times (rules CR6, CR7).

use std::{
    collections::{BTreeMap, hash_map::DefaultHasher},
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// How often the files are looked at: about twice a second.
pub const POLL: Duration = Duration::from_millis(500);

/// What a watched file looked like: when it was changed, how big it was and a fingerprint of its content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The modification time.
    time: Option<SystemTime>,
    /// The size in bytes.
    len: u64,
    /// The fingerprint of the content; 0 for a file that cannot be read.
    hash: u64,
}

impl Entry {
    /// Tells whether two states of a file are the same change-wise: the time alone does not count, a build or a test
    /// that rewrites a file with the content it had is no change (rule CR6).
    fn same(&self, other: &Self) -> bool {
        self.len == other.len && self.hash == other.hash
    }
}

/// Every watched file and how it looked.
pub type Snapshot = BTreeMap<PathBuf, Entry>;

/// Lists the files that differ in content between two snapshots, including those that were added or removed.
fn differ(before: &Snapshot, after: &Snapshot) -> Vec<PathBuf> {
    let changed = after
        .iter()
        .filter(|(path, entry)| !before.get(*path).is_some_and(|old| old.same(entry)))
        .map(|(path, _)| path.clone());
    let removed = before
        .keys()
        .filter(|path| !after.contains_key(*path))
        .cloned();
    changed.chain(removed).collect()
}

/// Tells whether a file is watched: the manifest, the build script, everything below `src` and the Rust and TOML files
/// elsewhere. `below_src` says whether the file lies below the `src` folder of its package.
fn watched(name: &str, below_src: bool) -> bool {
    let extension = Path::new(name).extension().and_then(|e| e.to_str());
    below_src || name == "build.rs" || matches!(extension, Some("rs" | "toml"))
}

/// Adds the watched files below `dir` to `found`, skipping `target`, hidden entries and the folders of other packages.
/// `below_src` says whether `dir` lies below the `src` folder of the package; `top` whether it is the package folder.
fn collect(dir: &Path, below_src: bool, top: bool, cache: &Snapshot, found: &mut Snapshot) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if name.starts_with('.') || (top && name == "target") {
            continue;
        }
        if kind.is_dir() {
            // A folder with its own manifest is another package: it is watched if the application depends on it.
            if path.join("Cargo.toml").is_file() {
                continue;
            }
            collect(
                &path,
                below_src || (top && name == "src"),
                false,
                cache,
                found,
            );
        } else if kind.is_file() && watched(&name, below_src) {
            note(&path, cache, found);
        }
    }
}

/// Records one file. The content is read only when the time or the size differ from what `cache` has; a file that
/// cannot be read is recorded without a fingerprint.
fn note(path: &Path, cache: &Snapshot, found: &mut Snapshot) {
    let meta = fs::metadata(path).ok();
    let time = meta.as_ref().and_then(|meta| meta.modified().ok());
    let len = meta.as_ref().map_or(0, fs::Metadata::len);
    let known = cache
        .get(path)
        .filter(|old| old.time == time && old.len == len);
    let hash = match known {
        Some(old) => old.hash,
        None => fs::read(path).map_or(0, |content| {
            let mut hasher = DefaultHasher::new();
            content.hash(&mut hasher);
            hasher.finish()
        }),
    };
    found.insert(path.to_path_buf(), Entry { time, len, hash });
}

/// Records `path`: a file, or every file below a folder except hidden entries, `target` and `node_modules`.
fn collect_asset(path: &Path, cache: &Snapshot, found: &mut Snapshot) {
    if path.is_file() {
        note(path, cache, found);
        return;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let skipped = name.starts_with('.') || name == "target" || name == "node_modules";
        // A link to a folder is not followed, so that a loop of links ends.
        let linked_folder =
            entry.file_type().is_ok_and(|kind| kind.is_symlink()) && entry.path().is_dir();
        if !skipped && !linked_folder {
            collect_asset(&entry.path(), cache, found);
        }
    }
}

/// Looks at the files of a project, remembering the last look so that only files whose time changed are read again.
#[derive(Debug)]
pub struct Looker {
    /// The folders of the packages that matter.
    folders: Vec<PathBuf>,
    /// The manifest and the lock file of the workspace.
    files: Vec<PathBuf>,
    /// Files and folders watched whatever their names are: the page and the configuration of a window.
    assets: Vec<PathBuf>,
    /// What the last look found.
    last: Snapshot,
}

impl Looker {
    /// Watches the packages in `folders`, and `files` (the manifest and the lock file of the workspace).
    pub fn new(folders: Vec<PathBuf>, files: Vec<PathBuf>) -> Self {
        Self {
            folders,
            files,
            assets: Vec::new(),
            last: Snapshot::new(),
        }
    }

    /// Watches other folders from now on.
    pub fn set_folders(&mut self, folders: Vec<PathBuf>) {
        self.folders = folders;
    }

    /// Watches these files and folders too, with every file in them; one that does not exist is watched once it does.
    pub fn set_assets(&mut self, assets: Vec<PathBuf>) {
        self.assets = assets;
    }

    /// Looks at the files now.
    pub fn look(&mut self) -> Snapshot {
        let mut found = Snapshot::new();
        for folder in &self.folders {
            collect(folder, false, true, &self.last, &mut found);
        }
        for asset in &self.assets {
            collect_asset(asset, &self.last, &mut found);
        }
        for file in &self.files {
            note(file, &self.last, &mut found);
        }
        self.last.clone_from(&found);
        found
    }
}

/// Remembers what the files looked like and tells when they changed and then stopped changing.
#[derive(Debug)]
pub struct Watcher {
    /// What the files looked like when the last change was reported.
    seen: Snapshot,
}

impl Watcher {
    /// Starts from the state `seen`.
    pub fn new(seen: Snapshot) -> Self {
        Self { seen }
    }

    /// Tells whether the content of a file in `now` differs from what was last reported.
    pub fn changed(&self, now: &Snapshot) -> bool {
        !differ(&self.seen, now).is_empty()
    }

    /// Takes the state of the files that `own` selects from `now` as reported, so that what the tool itself wrote
    /// (the lock file) is no change.
    pub fn accept(&mut self, now: &Snapshot, own: impl Fn(&Path) -> bool) {
        self.seen.retain(|path, _| !own(path));
        let taken = now.iter().filter(|(path, _)| own(path));
        self.seen
            .extend(taken.map(|(path, entry)| (path.clone(), entry.clone())));
    }

    /// Starts again from the state `seen`, when the files to watch are other ones.
    pub fn reset(&mut self, seen: Snapshot) {
        self.seen = seen;
    }

    /// Waits until the files are quiet: looks again after every `pause` until two looks are the same. Returns the
    /// files that differ from what was last reported, and reports the new state.
    pub fn settle(
        &mut self,
        mut look: impl FnMut() -> Snapshot,
        mut pause: impl FnMut(),
    ) -> Vec<PathBuf> {
        let mut latest = look();
        loop {
            pause();
            let again = look();
            let quiet = differ(&latest, &again).is_empty();
            latest = again;
            if quiet {
                break;
            }
        }
        let changed = differ(&self.seen, &latest);
        self.seen = latest;
        changed
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, fs, time::UNIX_EPOCH};

    use super::*;

    /// A folder below the target folder that is removed when the test ends.
    struct Folder(PathBuf);

    impl Folder {
        /// Creates an empty folder named after the test.
        fn new(test: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("pravel-watch-{test}-{}", std::process::id()));
            fs::remove_dir_all(&path).ok();
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        /// Writes a file below the folder.
        fn write(&self, path: &str) {
            let file = self.0.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "x").unwrap();
        }

        /// Lists the watched files below the folder, relative to it.
        fn watched(&self) -> Vec<String> {
            let found = Looker::new(vec![self.0.clone()], Vec::new()).look();
            let relative = found.keys().map(|p| {
                p.strip_prefix(&self.0)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .replace('\\', "/")
            });
            relative.collect()
        }
    }

    impl Drop for Folder {
        /// Removes the folder.
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    /// CR6: everything below `src`, the manifest, the build script and Rust and TOML files elsewhere are watched; the
    /// target folder, hidden entries, the folders of other packages and the files an application writes are not.
    #[test]
    fn cr6_b_what_is_watched() {
        let folder = Folder::new("what");
        for path in [
            "Cargo.toml",
            "build.rs",
            "src/main.rs",
            "src/templates/page.html",
            "tests/a.rs",
            "config/app.toml",
            "Cargo.lock",
            "target/debug/x.rs",
            ".git/config.toml",
            ".hidden.rs",
            "src/.swap.rs",
            "data/app.db",
            "logs/out.log",
            "uploads/cat.png",
            "other/Cargo.toml",
            "other/src/lib.rs",
        ] {
            folder.write(path);
        }
        let mut found = folder.watched();
        found.sort();
        let expected = [
            "Cargo.toml",
            "build.rs",
            "config/app.toml",
            "src/main.rs",
            "src/templates/page.html",
            "tests/a.rs",
        ];
        assert_eq!(found, expected);
    }

    /// CR6: the manifest and the lock file of the workspace are watched wherever they are.
    #[test]
    fn cr6_c_the_files_of_the_workspace() {
        let folder = Folder::new("workspace");
        folder.write("Cargo.lock");
        let lock = folder.0.join("Cargo.lock");
        let found = Looker::new(Vec::new(), vec![lock.clone()]).look();
        assert!(found.contains_key(&lock));
    }

    /// A state of files for the tests of the watcher: the number of a file stands for its content, and for its time.
    fn state(files: &[(&str, u64)]) -> Snapshot {
        let entry = |at: u64| Entry {
            time: Some(UNIX_EPOCH + Duration::from_secs(at)),
            len: 1,
            hash: at,
        };
        files
            .iter()
            .map(|(name, at)| (PathBuf::from(name), entry(*at)))
            .collect()
    }

    /// CR6: after a change the watcher waits until two looks are the same, and reports the files that differ.
    #[test]
    fn cr6_d_the_quiet_period() {
        let mut watcher = Watcher::new(state(&[("a", 1), ("b", 1)]));
        let looks = RefCell::new(
            vec![
                state(&[("a", 2), ("b", 1)]),
                state(&[("a", 3), ("b", 1)]),
                state(&[("a", 3), ("b", 4)]),
                state(&[("a", 3), ("b", 4)]),
            ]
            .into_iter(),
        );
        let pauses = RefCell::new(0);
        let changed = watcher.settle(
            || looks.borrow_mut().next().unwrap(),
            || *pauses.borrow_mut() += 1,
        );
        assert_eq!(changed, [PathBuf::from("a"), PathBuf::from("b")]);
        // Three looks followed by a pause each: the last two agreed.
        assert_eq!(*pauses.borrow(), 3);
        assert!(!watcher.changed(&state(&[("a", 3), ("b", 4)])));
        assert!(watcher.changed(&state(&[("a", 3), ("b", 5)])));
    }

    /// CR6: a file written again with the content it had is no change, however its time and size were read; a file
    /// that really changed is.
    #[test]
    fn cr6_f_the_content_decides() {
        let folder = Folder::new("content");
        folder.write("src/a.rs");
        let mut looker = Looker::new(vec![folder.0.clone()], Vec::new());
        let watcher = Watcher::new(looker.look());
        let file = folder.0.join("src/a.rs");
        fs::write(&file, "x").unwrap();
        let later = SystemTime::now() + Duration::from_secs(3600);
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert!(!watcher.changed(&looker.look()));
        fs::write(&file, "y").unwrap();
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(later + Duration::from_secs(5))
            .unwrap();
        assert!(watcher.changed(&looker.look()));
    }

    /// CR6: what the build wrote to the lock file is accepted and is no change; other files stay as they were.
    #[test]
    fn cr6_g_the_lock_file_of_our_own_build() {
        let mut watcher = Watcher::new(state(&[("Cargo.lock", 1), ("src/a.rs", 1)]));
        let now = state(&[("Cargo.lock", 2), ("src/a.rs", 2)]);
        assert!(watcher.changed(&now));
        watcher.accept(&now, |path| path.ends_with("Cargo.lock"));
        assert!(watcher.changed(&now));
        let changed = watcher.settle(|| now.clone(), || {});
        assert_eq!(changed, [PathBuf::from("src/a.rs")]);
    }

    /// CR6: a file that was added or removed is a change.
    #[test]
    fn cr6_e_added_and_removed_files() {
        let mut watcher = Watcher::new(state(&[("a", 1), ("gone", 1)]));
        let now = state(&[("a", 1), ("new", 1)]);
        let changed = watcher.settle(|| now.clone(), || {});
        assert_eq!(changed, [PathBuf::from("new"), PathBuf::from("gone")]);
    }
}
