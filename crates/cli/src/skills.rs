//! The skills for AI assistants in `.claude/skills`: which ones an application holds, the record of what pravel wrote
//! there, and `pravel update --skills` (rules SK1 to SK13). NestJS has no skills in an application, so nothing here has
//! a counterpart in it.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

use serde_json::{Map, Value, json};

use crate::{
    agents::{self, SKILL},
    cargo::Cargo,
    plan::{Before, Plan, shown},
    project::{Package, Project},
    task::Task,
};

/// The folder of the skills in an application, where Claude Code finds them. `AGENTS.md` names it for other tools.
pub const SKILLS: &str = ".claude/skills";

/// The record of what pravel wrote. The dot and its place beside the folders keep an assistant from reading it as a
/// skill.
pub const RECORD: &str = ".claude/skills/.pravel.json";

/// The extensions whose skill is copied, without `pravel-`. A skill gives instructions to an assistant, so a package of
/// somebody else does not get one in by its name.
const EXTENSIONS: [&str; 17] = [
    "app",
    "auth",
    "cache",
    "config",
    "cqrs",
    "event-emitter",
    "http-client",
    "openapi",
    "orm",
    "queue",
    "schedule",
    "terminus",
    "throttler",
    "transport-nats",
    "transport-redis",
    "validation",
    "websockets",
];

/// The name under which the record keeps `AGENTS.md`.
const AGENTS: &str = "AGENTS.md";

/// The version of this tool, and of the texts inside it.
const CLI: &str = env!("CARGO_PKG_VERSION");

/// Returns the path of the skill `name`, relative to the application.
pub fn skill_path(name: &str) -> PathBuf {
    [SKILLS, name, "SKILL.md"].iter().collect()
}

/// Tells whether `name` is an extension of pravel with a skill.
fn is_extension(name: &str) -> bool {
    name.strip_prefix("pravel-")
        .is_some_and(|short| EXTENSIONS.contains(&short))
}

/// Tells whether `name` can have a skill. Only such a name is ever made into a path or printed from the record.
fn has_a_skill(name: &str) -> bool {
    name == "pravel" || is_extension(name)
}

/// Returns the FNV-1a hash of a text, with `\r\n` read as `\n`, as 16 hexadecimal digits.
fn hash(text: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut bytes = text.iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        if byte == b'\r' && bytes.peek() == Some(&b'\n') {
            continue;
        }
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// What was written into an application, from `.claude/skills/.pravel.json`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Record(BTreeMap<String, Entry>);

/// The version and the hash of a file when pravel wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The version of the package the text is from.
    pub version: String,
    /// The hash of the text.
    pub hash: String,
}

impl Entry {
    /// Describes the text of a version.
    fn of(version: &str, text: &[u8]) -> Self {
        Self {
            version: version.to_owned(),
            hash: hash(text),
        }
    }

    /// Returns the entry as the record holds it.
    fn json(&self) -> Value {
        json!({ "version": self.version, "hash": self.hash })
    }
}

/// Returns the record file below `root`: what is there, and its content with the keys that pravel does not know. A
/// missing file is empty. Fails when there is one that does not read as a record, which must not be written over.
fn raw_record(root: &Path) -> Result<(Before, Map<String, Value>), String> {
    let failed = |error: String| {
        format!(
            "`{RECORD}` does not read as a record: {error}. If Git left conflict markers in it, keep one side of each; or delete it, and a skill that differs from the new text is then kept. Nothing was changed"
        )
    };
    let bytes = match fs::read(root.join(RECORD)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Ok((Before::Nothing, Map::new()));
        }
        Err(error) => return Err(failed(error.to_string())),
    };
    // Some editors of Windows put a byte order mark before the text.
    let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let map = serde_json::from_slice(text).map_err(|error| failed(error.to_string()))?;
    Ok((Before::File(bytes), map))
}

/// Returns the text of a record file.
fn record_text(record: Map<String, Value>) -> String {
    format!("{:#}\n", Value::Object(record))
}

/// Returns the record of a new application: each file with its text, in the version of this tool.
pub fn new_record(files: &[(&str, &str)]) -> String {
    let entries = files.iter().map(|(name, text)| {
        let entry = Entry::of(CLI, text.as_bytes());
        ((*name).to_owned(), entry.json())
    });
    record_text(entries.collect())
}

/// Plans the record below `root` with these entries, when that changes it (rule SK1). It is the last file of the plan,
/// so an interrupted run never records a text that was not written. Fails when the record does not read.
fn plan_record(plan: &mut Plan, root: &Path, entries: &[(String, Entry)]) -> Result<(), String> {
    let (there, before) = raw_record(root)?;
    let mut after = before.clone();
    for (name, entry) in entries {
        after.insert(name.clone(), entry.json());
    }
    if after != before {
        plan.put(RECORD, there, record_text(after));
    }
    Ok(())
}

impl Record {
    /// Reads the record below `root`. A missing file or one that does not read is an empty record.
    pub fn read(root: &Path) -> Self {
        let (_, map) = raw_record(root).unwrap_or((Before::Nothing, Map::new()));
        let entries = map.into_iter().filter_map(|(name, value)| {
            let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
            let entry = Entry {
                version: text("version")?,
                hash: text("hash")?,
            };
            Some((name, entry))
        });
        Self(entries.collect())
    }

    /// Tells whether `text` is what pravel wrote for `name`, whatever its line ends are.
    pub fn is_unchanged(&self, name: &str, text: &[u8]) -> bool {
        self.0
            .get(name)
            .is_some_and(|entry| entry.hash == hash(text))
    }

    /// Returns the names whose version differs from the one in the `Cargo.lock` at `lock`, in order. A package that the
    /// lock file does not have is not named, and nothing is without that file.
    pub fn outdated(&self, lock: &Path) -> Vec<String> {
        let text = fs::read_to_string(lock).unwrap_or_default();
        let mut versions: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut name = None;
        for line in text.lines() {
            let value = |key: &str| line.strip_prefix(key)?.strip_suffix('"');
            if let Some(found) = value("name = \"") {
                name = Some(found);
            } else if let (Some(of), Some(version)) = (name, value("version = \"")) {
                versions.entry(of).or_default().push(version);
                name = None;
            }
        }
        let differs = |(name, entry): &(&String, &Entry)| {
            versions
                .get(name.as_str())
                .is_some_and(|found| !found.contains(&entry.version.as_str()))
        };
        self.0
            .iter()
            .filter(|(name, _)| has_a_skill(name))
            .filter(differs)
            .map(|(name, _)| name.clone())
            .collect()
    }
}

/// Returns the folder that holds the skills of `package` (rule SK2): that of the package when it has the skill of
/// pravel, else that of the workspace when it does, else that of the package.
fn place<'a>(project: &'a Project, package: &'a Package) -> &'a Path {
    [package.dir.as_path(), project.root.as_path()]
        .into_iter()
        .find(|root| has_skill_folder(root))
        .unwrap_or(&package.dir)
}

/// Tells whether `root` has the folder of the skill of pravel.
fn has_skill_folder(root: &Path) -> bool {
    root.join(SKILLS).join("pravel").is_dir()
}

/// Returns the first folder or file on the way from `root` down to `path` that is a link, which on Windows includes a
/// junction. Writing through it would change what is outside the application.
fn linked(root: &Path, path: &Path) -> Option<PathBuf> {
    let mut seen = PathBuf::new();
    path.components().find_map(|component| {
        seen.push(component);
        let found = root.join(&seen).symlink_metadata();
        found
            .is_ok_and(|found| found.file_type().is_symlink())
            .then(|| seen.clone())
    })
}

/// Fails when `.claude`, `.claude/skills` or the record below `root` is a link.
fn refuse_links(root: &Path) -> Result<(), String> {
    match linked(root, Path::new(RECORD)) {
        None => Ok(()),
        Some(link) => Err(format!(
            "`{}` is a link, and pravel writes nothing through a link. Make it a part of the application, or copy the skills by hand. Nothing was changed",
            shown(&link)
        )),
    }
}

/// Tells whether `package` has a record, so there is something to compare after `add`.
pub fn is_recorded(project: &Project, package: &Package) -> bool {
    place(project, package).join(RECORD).is_file()
}

/// Returns the skills of `package` that are older than the versions in `Cargo.lock` (rules SK12, SK13) and that
/// `update --skills` would replace: one that the user changed or deleted is not named, as that would be said for ever.
pub fn stale(project: &Project, package: &Package) -> Vec<String> {
    let root = place(project, package);
    let record = Record::read(root);
    let replaceable = |name: &String| {
        let path = skill_path(name);
        linked(root, &path).is_none()
            && fs::read(root.join(path)).is_ok_and(|text| record.is_unchanged(name, &text))
    };
    let mut outdated = record.outdated(&project.root.join("Cargo.lock"));
    outdated.retain(replaceable);
    outdated
}

/// Returns the line that says which skills are old and what to run.
pub fn notice(outdated: &[String]) -> String {
    format!(
        "skills for AI assistants are out of date ({}): pravel update --skills",
        outdated.join(", ")
    )
}

/// Tells whether `add` names an extension with a skill.
pub fn may_bring_a_skill(task: &Task) -> bool {
    let named = |text: &String| is_extension(text.split('@').next().unwrap_or(text));
    task.dependencies.iter().any(named)
}

/// What follows `add`: with `copy`, the skills of the extensions that have none yet; then a line when a skill is older
/// than the version in use. A problem is told and is no failure: the dependency is there already.
pub fn after_add(cargo: &Cargo, cwd: &Path, app: Option<&str>, copy: bool, out: &mut dyn Write) {
    if copy && let Err(error) = copy_skills(cargo, cwd, app, out) {
        writeln!(
            out,
            "note: the skills for AI assistants were not updated: {error}"
        )
        .ok();
    }
    let outdated = cargo
        .metadata(cwd, false)
        .and_then(|json| Project::parse(&json))
        .and_then(|project| Ok(stale(&project, project.select(app, cwd, false)?)));
    if let Ok(outdated) = outdated
        && !outdated.is_empty()
    {
        writeln!(out, "{}", notice(&outdated)).ok();
    }
}

/// Copies the skills of the extensions that the package uses from their sources. Does nothing in an application without
/// the skill of pravel, and leaves a skill that exists as it is. Tells `out` about each new file. Fails when Cargo
/// cannot read the project or a file cannot be written.
fn copy_skills(
    cargo: &Cargo,
    cwd: &Path,
    app: Option<&str>,
    out: &mut dyn Write,
) -> Result<(), String> {
    let project = Project::parse(&cargo.metadata(cwd, false)?)?;
    let package = project.select(app, cwd, false)?;
    let has_skills = |root: &&Path| root.join(skill_path("pravel")).is_file();
    // In a workspace the files may be next to the manifest of the workspace.
    let Some(root) = [package.dir.as_path(), project.root.as_path()]
        .into_iter()
        .find(has_skills)
    else {
        return Ok(());
    };
    let missing: BTreeSet<&str> = package
        .dependencies
        .iter()
        .map(|(name, _)| name.as_str())
        .filter(|name| {
            is_extension(name) && root.join(skill_path(name)).symlink_metadata().is_err()
        })
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    refuse_links(root)?;
    // The graph has the folder of every dependency, also of one from crates.io.
    let (sources, _) = resolved(&cargo.metadata(cwd, true)?, &[&package.name], None);
    let mut plan = Plan::default();
    let mut entries = Vec::new();
    let mut created = Vec::new();
    for name in missing {
        let path = skill_path(name);
        if let Some(link) = linked(root, &path) {
            let link = shown(&link);
            writeln!(
                out,
                "note: `{link}` is a link, so the skill of {name} was not written"
            )
            .ok();
            continue;
        }
        // An older version of an extension may have no skill.
        if let Ok(offer) = extension_offer(name, sources.get(name)) {
            entries.push((name.to_owned(), Entry::of(&offer.version, &offer.text)));
            created.push(shown(&path));
            plan.put(path, Before::Nothing, offer.text);
        }
    }
    if created.is_empty() {
        return Ok(());
    }
    plan_record(&mut plan, root, &entries)?;
    plan.apply(root)?;
    for path in created {
        writeln!(out, "created  {path}").ok();
    }
    Ok(())
}

/// A package of pravel as the dependency graph resolved it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Resolved {
    /// Its version.
    version: String,
    /// The folder of its manifest.
    dir: PathBuf,
    /// Where Cargo took it from: `registry+..`, `git+..`, or nothing for a folder.
    source: Option<String>,
}

/// Returns, from the output of `cargo metadata`, the packages of pravel that the members named `members` depend on. When
/// none of them depends on `pravel` itself, any `pravel` of the graph stands for it. Of two versions, that of the
/// member `first` is taken; the second result says which was taken where `first` does not decide.
fn resolved(
    metadata: &str,
    members: &[&str],
    first: Option<&str>,
) -> (BTreeMap<String, Resolved>, Vec<String>) {
    let metadata: Value = serde_json::from_str(metadata).unwrap_or_default();
    let list = |value: &Value, pointer: &str| -> Vec<Value> {
        let found = value.pointer(pointer).and_then(Value::as_array);
        found.cloned().unwrap_or_default()
    };
    let text = |value: &Value, key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    let mut packages: BTreeMap<String, (String, Resolved)> = BTreeMap::new();
    for package in list(&metadata, "/packages") {
        let manifest = text(&package, "manifest_path");
        let folder = manifest
            .as_deref()
            .and_then(|path| Path::new(path).parent());
        if let (Some(id), Some(name), Some(version), Some(dir)) = (
            text(&package, "id"),
            text(&package, "name"),
            text(&package, "version"),
            folder,
        ) {
            let found = Resolved {
                version,
                dir: dir.to_path_buf(),
                source: text(&package, "source"),
            };
            packages.insert(id, (name, found));
        }
    }
    let workspace = list(&metadata, "/workspace_members");
    let chosen: BTreeSet<&str> = workspace
        .iter()
        .filter_map(Value::as_str)
        .filter(|id| {
            packages
                .get(*id)
                .is_some_and(|(name, _)| members.contains(&name.as_str()))
        })
        .collect();
    let mut wanted = Vec::new();
    for node in list(&metadata, "/resolve/nodes") {
        if let Some(id) = text(&node, "id")
            && chosen.contains(id.as_str())
        {
            let preferred = packages
                .get(&id)
                .is_some_and(|(name, _)| first == Some(name.as_str()));
            let deps = list(&node, "/deps");
            let deps = deps.iter().filter_map(|dep| text(dep, "pkg"));
            wanted.extend(deps.map(|dep| (preferred, dep)));
        }
    }
    wanted.sort_by_key(|(preferred, _)| !preferred);
    let pravel = packages.iter().find(|(_, (name, _))| name == "pravel");
    wanted.extend(pravel.map(|(id, _)| (false, id.clone())));
    let mut found = BTreeMap::new();
    let mut decided = BTreeSet::new();
    let mut versions: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (at, (preferred, id)) in wanted.iter().enumerate() {
        if let Some((name, package)) = packages.get(id)
            && has_a_skill(name)
        {
            found.entry(name.clone()).or_insert_with(|| package.clone());
            if *preferred {
                decided.insert(name.as_str());
            }
            // The last one is the stand-in for `pravel`, which no member asked for.
            if at + 1 < wanted.len() || pravel.is_none() {
                versions.entry(name).or_default().insert(&package.version);
            }
        }
    }
    let notes = versions
        .iter()
        .filter(|(name, of)| of.len() > 1 && !decided.contains(*name))
        .filter_map(|(name, of)| {
            let taken = &found.get(*name)?.version;
            let all: Vec<&str> = of.iter().copied().collect();
            Some(format!(
                "the workspace uses {name} {}: the skill is the one of {taken}. `-p <package>` takes the one of a package",
                all.join(" and ")
            ))
        })
        .collect();
    (found, notes)
}

/// The text a skill should have, and the version it is for.
#[derive(Debug, PartialEq, Eq)]
struct Offer {
    /// The version of the package the text is from.
    version: String,
    /// The text.
    text: Vec<u8>,
}

/// Returns the skill of pravel for the `pravel` in use (rule SK6): the file of the repository for a folder or Git, and
/// the text inside this tool for the registry, only in the same version. Fails with the reason when there is none.
fn pravel_offer(package: &Resolved) -> Result<Offer, String> {
    let version = package.version.clone();
    let registry = package
        .source
        .as_deref()
        .is_some_and(|source| !source.starts_with("git+"));
    if registry {
        if version != CLI {
            return Err(format!(
                "it needs pravel-cli {version}, and this is {CLI}: cargo install --locked pravel-cli --version {version}"
            ));
        }
        let text = SKILL.as_bytes().to_vec();
        return Ok(Offer { version, text });
    }
    let repository = package.dir.parent().and_then(Path::parent);
    let file = repository.map(|root| root.join("skills").join("pravel").join("SKILL.md"));
    match file.and_then(|file| fs::read(file).ok()) {
        Some(text) => Ok(Offer { version, text }),
        None => Err(format!(
            "`pravel` {version} comes from a folder without skills/pravel/SKILL.md"
        )),
    }
}

/// Returns the skill of the extension `name` from its source. Fails with the reason when there is none.
fn extension_offer(name: &str, package: Option<&Resolved>) -> Result<Offer, String> {
    let Some(package) = package else {
        return Err(format!(
            "the source of {name} is not in the dependency graph of this machine: an optional dependency, or one of another platform"
        ));
    };
    let version = package.version.clone();
    match fs::read(package.dir.join("skills").join(name).join("SKILL.md")) {
        Ok(text) => Ok(Offer { version, text }),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            Err(format!("{name} {version} has no skill"))
        }
        Err(error) => Err(format!(
            "the skill of {name} {version} does not read: {error}"
        )),
    }
}

/// What is where a skill belongs.
enum Found {
    /// Nothing.
    Nothing,
    /// A file, with its content.
    File(Vec<u8>),
    /// A link, with the content it leads to.
    Link(Option<Vec<u8>>),
    /// Something that does not read, with why.
    Unreadable(String),
}

/// Looks at the place of a skill without changing it.
fn look(path: &Path) -> Found {
    match path.symlink_metadata() {
        Err(error) if error.kind() == ErrorKind::NotFound => Found::Nothing,
        Err(error) => Found::Unreadable(error.to_string()),
        Ok(metadata) if metadata.file_type().is_symlink() => Found::Link(fs::read(path).ok()),
        Ok(_) => match fs::read(path) {
            Ok(text) => Found::File(text),
            Err(error) => Found::Unreadable(error.to_string()),
        },
    }
}

/// What became of a skill (rule SK3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// There was none.
    Created,
    /// The user had not changed it, and the text is new.
    Updated,
    /// It has the new text.
    Current,
    /// The user's text stays.
    Kept,
    /// There is no text for it.
    Skipped,
    /// The application does not depend on its extension any more.
    Unused,
}

impl State {
    /// Returns the word for the state.
    fn word(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Updated => "updated",
            Self::Current => "current",
            Self::Kept => "kept",
            Self::Skipped => "skipped",
            Self::Unused => "unused",
        }
    }
}

/// One skill in the result.
#[derive(Debug)]
struct Outcome {
    /// The name of the skill.
    name: String,
    /// What became of it.
    state: State,
    /// Why it was left, for the states that leave it.
    reason: Option<String>,
    /// The command that replaces it, when the reason ends by naming one.
    command: Option<String>,
    /// Whether the user's text was moved to `SKILL.md.old`.
    set_aside: bool,
}

impl Outcome {
    /// Describes a skill that needs no explanation.
    fn new(name: &str, state: State) -> Self {
        Self {
            name: name.to_owned(),
            state,
            reason: None,
            command: None,
            set_aside: false,
        }
    }

    /// Describes a skill that was left for this reason.
    fn left(name: &str, state: State, reason: String) -> Self {
        Self {
            reason: Some(reason),
            ..Self::new(name, state)
        }
    }

    /// Returns the path of the skill as it is shown.
    fn path(&self) -> String {
        shown(&skill_path(&self.name))
    }

    /// Returns the result for a program (rule SK10).
    fn json(&self) -> Value {
        let mut value = Map::new();
        value.insert("name".to_owned(), json!(self.name));
        value.insert("path".to_owned(), json!(self.path()));
        value.insert("state".to_owned(), json!(self.state.word()));
        if let Some(reason) = &self.reason {
            let reason = match &self.command {
                Some(command) => format!("{reason} {command}"),
                None => reason.clone(),
            };
            value.insert("reason".to_owned(), json!(reason));
        }
        Value::Object(value)
    }

    /// Returns the lines for people (rule SK10).
    fn text(&self) -> String {
        let mut text = format!("{:<9}{}", self.state.word(), self.path());
        if let Some(reason) = &self.reason {
            text.push_str(&format!(": {reason}"));
        }
        if let Some(command) = &self.command {
            text.push_str(&format!("\n           {command}"));
        }
        if self.set_aside {
            text.push_str(", and yours is SKILL.md.old");
        }
        text.push('\n');
        text
    }
}

/// What a run of `update --skills` did.
#[derive(Debug)]
struct Report {
    /// Each skill that was looked at.
    skills: Vec<Outcome>,
    /// The lines that a new `AGENTS.md` has and the user's does not.
    agents_md: Vec<String>,
    /// What else the user should know.
    notes: Vec<String>,
}

impl Report {
    /// Returns what to do after files changed, when any did.
    fn next(&self) -> Option<String> {
        let written = |one: &Outcome| matches!(one.state, State::Created | State::Updated);
        if !self.skills.iter().any(written) {
            return None;
        }
        let mut next = "read the skills that changed again before you write code".to_owned();
        if self.skills.iter().any(|one| one.set_aside) {
            next.push_str("; copy what you still need from SKILL.md.old beside them");
        }
        Some(next)
    }

    /// Returns the result for a program (rule SK10).
    fn json(&self) -> Value {
        let skills: Vec<Value> = self.skills.iter().map(Outcome::json).collect();
        let mut value = json!({ "skills": skills, "agents_md": self.agents_md });
        if let Some(fields) = value.as_object_mut() {
            if !self.notes.is_empty() {
                fields.insert("notes".to_owned(), json!(self.notes));
            }
            if let Some(next) = self.next() {
                fields.insert("next".to_owned(), json!(next));
            }
        }
        value
    }

    /// Returns the result for people (rule SK10): one line for all the skills that are up to date.
    fn text(&self) -> String {
        let current = |one: &&Outcome| one.state == State::Current;
        let count = self.skills.iter().filter(current).count();
        let mut text: String = self
            .skills
            .iter()
            .filter(|one| !current(one))
            .map(Outcome::text)
            .collect();
        let others = count < self.skills.len();
        match (count, others) {
            (0, _) => {}
            (1, false) => text.push_str("the skill is up to date\n"),
            (_, false) => text.push_str(&format!("all {count} skills are up to date\n")),
            (1, true) => text.push_str("the other skill is up to date\n"),
            (_, true) => text.push_str(&format!("the other {count} skills are up to date\n")),
        }
        if !self.agents_md.is_empty() {
            text.push_str("a new AGENTS.md has these lines; add to yours what you want:\n");
            for line in &self.agents_md {
                text.push_str(&format!("  {line}\n"));
            }
        }
        for note in &self.notes {
            text.push_str(&format!("note: {note}\n"));
        }
        if let Some(next) = self.next() {
            text.push_str(&format!("{next}\n"));
        }
        text
    }
}

/// Replaces the skills that the user has not changed, and prints what became of each. Returns the exit code, or fails
/// when it cannot be done; with `--json` the failure is printed and the code is 1 (rules SK10, SK11). NestJS has no
/// counterpart: its applications hold no skills.
pub fn update(task: &Task, cargo: &Cargo, cwd: &Path, out: &mut dyn Write) -> Result<u8, String> {
    let report = run(task, cargo, cwd);
    if !task.json {
        write!(out, "{}", report?.text()).ok();
        return Ok(0);
    }
    let (code, value) = match report {
        Ok(report) => (0, report.json()),
        Err(message) => (1, json!({ "error": message })),
    };
    writeln!(out, "{value}").ok();
    Ok(code)
}

/// Returns the folder of the skills and the members whose dependencies count (rule SK2).
fn scope<'a>(
    project: &'a Project,
    app: Option<&str>,
    cwd: &Path,
) -> Result<(&'a Path, Vec<&'a Package>), String> {
    let root = project.root.as_path();
    let (place, package) = match project.select(app, cwd, false) {
        Ok(package) => (place(project, package), Some(package)),
        // The root of a workspace may be in no package and hold the skills of all.
        Err(error) => {
            let same = fs::canonicalize(cwd).ok() == fs::canonicalize(root).ok();
            if app.is_some() || !same || !has_skill_folder(root) {
                return Err(error);
            }
            (root, None)
        }
    };
    let members = match package {
        Some(package) if place != root => vec![package],
        _ => project.members(),
    };
    Ok((place, members))
}

/// Tells whether Cargo failed because something is not on this machine: a download, a Git repository, or a package or
/// version that the copy of a registry index does not have. Its note about offline mode alone does not say so, as it
/// comes with other failures too.
fn is_missing_offline(error: &str) -> bool {
    error.contains("attempting to make an HTTP request")
        || error.contains("in the offline mode")
        || error
            .lines()
            .any(|line| line.starts_with("location searched: ") && line.ends_with("index"))
}

/// Does the work of [`update`]: decides what becomes of every file, then writes them all in one plan.
fn run(task: &Task, cargo: &Cargo, cwd: &Path) -> Result<Report, String> {
    let project = Project::parse(&cargo.metadata(cwd, false)?)?;
    let (root, members) = scope(&project, task.app.as_deref(), cwd)?;
    refuse_links(root)?;
    // Fails here, before anything is decided, for a record that does not read.
    raw_record(root)?;
    let used: BTreeSet<&str> = members
        .iter()
        .flat_map(|member| &member.dependencies)
        .map(|(name, _)| name.as_str())
        .filter(|name| is_extension(name))
        .collect();
    let choices: Vec<&str> = ["pravel"].into_iter().chain(used.iter().copied()).collect();
    let named: BTreeSet<&str> = task.dependencies.iter().map(String::as_str).collect();
    if let Some(unknown) = named.iter().find(|name| !choices.contains(name)) {
        return Err(format!(
            "`{unknown}` is not a skill of this application. Choose from: {}",
            choices.join(", ")
        ));
    }
    let lock = project.root.join("Cargo.lock");
    let locked = fs::read(&lock).ok();
    let graph = cargo.metadata_offline(cwd).map_err(|error| {
        // Anything else, such as a manifest that is wrong, is for Cargo to explain.
        match is_missing_offline(&error) {
            true => format!(
                "the dependencies are not on this machine yet. Run `cargo fetch`, then this again: {error}"
            ),
            false => error,
        }
    })?;
    let names: Vec<&str> = members.iter().map(|member| member.name.as_str()).collect();
    let (sources, mut notes) = resolved(&graph, &names, task.app.as_deref());
    if fs::read(&lock).ok() != locked {
        notes.push("Cargo.lock was written to match Cargo.toml, as a build would do".to_owned());
    }
    if !sources.contains_key("pravel") && used.is_empty() {
        return Err(format!("`{}` does not depend on pravel", names.join(", ")));
    }

    let record = Record::read(root);
    let mut plan = Plan::default();
    let mut entries = Vec::new();
    let mut skills = Vec::new();
    for name in choices {
        if !named.is_empty() && !named.contains(name) {
            continue;
        }
        let offer = match name {
            "pravel" => sources
                .get(name)
                .ok_or_else(|| "the application does not depend on `pravel`".to_owned())
                .and_then(pravel_offer),
            _ => extension_offer(name, sources.get(name)),
        };
        let offer = match offer {
            Ok(offer) => offer,
            Err(reason) => {
                skills.push(Outcome::left(name, State::Skipped, reason));
                continue;
            }
        };
        let outcome = decide(task, root, name, &record, &offer, &mut plan)?;
        if outcome.state != State::Kept {
            entries.push((name.to_owned(), Entry::of(&offer.version, &offer.text)));
        }
        skills.push(outcome);
    }
    let mut agents_md = Vec::new();
    if named.is_empty() {
        for short in EXTENSIONS {
            let name = format!("pravel-{short}");
            if !used.contains(name.as_str())
                && root.join(skill_path(&name)).symlink_metadata().is_ok()
            {
                let reason = format!(
                    "the application does not depend on {name} any more: delete {SKILLS}/{name} if nothing in it is yours"
                );
                skills.push(Outcome::left(&name, State::Unused, reason));
            }
        }
        agents_md = new_agent_lines(root, &record);
    }
    plan_record(&mut plan, root, &entries)?;
    plan.apply(root)?;
    Ok(Report {
        skills,
        agents_md,
        notes,
    })
}

/// Decides what becomes of one skill that has a new text, and plans its files (rules SK3, SK4). Fails when `--force`
/// would have to replace an earlier `SKILL.md.old`.
fn decide(
    task: &Task,
    root: &Path,
    name: &str,
    record: &Record,
    offer: &Offer,
    plan: &mut Plan,
) -> Result<Outcome, String> {
    let path = skill_path(name);
    let new = hash(&offer.text);
    // The folder of the skill: a link higher up has stopped the command already.
    if let Some(link) = path.parent().and_then(|folder| linked(root, folder)) {
        let reason = format!(
            "`{}` is a link, and pravel writes nothing through a link",
            shown(&link)
        );
        return Ok(Outcome::left(name, State::Kept, reason));
    }
    let full = root.join(&path);
    let (why, there) = match look(&full) {
        Found::Nothing => {
            plan.put(path, Before::Nothing, offer.text.clone());
            return Ok(Outcome::new(name, State::Created));
        }
        Found::File(text) | Found::Link(Some(text)) if hash(&text) == new => {
            return Ok(Outcome::new(name, State::Current));
        }
        Found::File(text) if record.is_unchanged(name, &text) => {
            plan.put(path, Before::File(text), offer.text.clone());
            return Ok(Outcome::new(name, State::Updated));
        }
        Found::File(text) if record.0.contains_key(name) => ("you changed it", Before::File(text)),
        Found::File(text) => (
            "pravel does not know whether you changed it, as it has no record of it",
            Before::File(text),
        ),
        Found::Link(_) => (
            "it is a link, which pravel does not write through",
            Before::Link(fs::read_link(&full).map_err(|error| error.to_string())?),
        ),
        Found::Unreadable(error) => {
            let reason = format!("it cannot be read: {error}");
            return Ok(Outcome::left(name, State::Kept, reason));
        }
    };
    let old = path.with_file_name("SKILL.md.old");
    let taken = root.join(&old).symlink_metadata().is_ok();
    if task.force {
        if taken {
            return Err(format!(
                "`{}` already exists. Move it away, then run this again. Nothing was changed",
                shown(&old)
            ));
        }
        plan.put_keeping(path, there, offer.text.clone(), old);
        return Ok(Outcome {
            set_aside: true,
            ..Outcome::new(name, State::Updated)
        });
    }
    let package = task
        .app
        .as_ref()
        .map_or_else(String::new, |app| format!(" -p {app}"));
    let first = match taken {
        true => "SKILL.md.old is there already: move it away, then run:",
        false => "To take the new text and keep yours as SKILL.md.old:",
    };
    Ok(Outcome {
        command: Some(format!("pravel update --skills {name} --force{package}")),
        ..Outcome::left(name, State::Kept, format!("{why}. {first}"))
    })
}

/// Returns the lines that the `AGENTS.md` of this tool has and the one of the application does not, when that one is
/// still what pravel wrote (rule SK7). It is never written.
fn new_agent_lines(root: &Path, record: &Record) -> Vec<String> {
    let Ok(old) = fs::read(root.join(AGENTS)) else {
        return Vec::new();
    };
    if !record.is_unchanged(AGENTS, &old) {
        return Vec::new();
    }
    let old = String::from_utf8_lossy(&old);
    let known: BTreeSet<&str> = old.lines().collect();
    agents::agents_md()
        .lines()
        .filter(|line| !line.trim().is_empty() && !known.contains(line))
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder below the temporary directory that is removed when the test ends.
    struct Scratch(PathBuf);

    impl Scratch {
        /// Creates an empty folder of the given name.
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("pravel-cli-skills-{}-{name}", std::process::id()));
            fs::remove_dir_all(&path).ok();
            fs::create_dir_all(path.join(SKILLS)).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        /// Removes the folder.
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    /// AS2: only the extensions of pravel are asked for a skill, not any package with such a name.
    #[test]
    fn as2_whose_skills_are_copied() {
        assert!(is_extension("pravel-orm"));
        assert!(is_extension("pravel-event-emitter"));
        for other in ["orm", "pravel", "pravel-testing", "pravel-evil", "serde"] {
            assert!(!is_extension(other), "{other}");
        }
    }

    /// 2.2: the known values of FNV-1a, the same hash for both line ends, and another for one changed letter.
    #[test]
    fn sk_the_hash_of_a_text() {
        assert_eq!(hash(b""), "cbf29ce484222325");
        assert_eq!(hash(b"a"), "af63dc4c8601ec8c");
        assert_eq!(hash(b"foobar"), "85944171f73967e8");
        assert_eq!(hash(b"one\r\ntwo\r\n"), hash(b"one\ntwo\n"));
        assert_ne!(hash(b"one\rtwo"), hash(b"one\ntwo"));
        assert_ne!(hash(b"one\ntwo\n"), hash(b"one\ntwe\n"));
    }

    /// SK1, 2.2: a record that is no JSON is empty, unknown keys stay, and nothing is written when nothing changes.
    #[test]
    fn sk1_reads_and_writes_the_record() {
        let scratch = Scratch::new("record");
        fs::write(scratch.0.join(RECORD), "<<<<<<< ours\n").unwrap();
        assert_eq!(Record::read(&scratch.0), Record::default());
        let error = plan_record(&mut Plan::default(), &scratch.0, &[]).unwrap_err();
        assert!(
            error.starts_with("`.claude/skills/.pravel.json` does not read"),
            "{error}"
        );
        fs::write(
            scratch.0.join(RECORD),
            "\u{feff}{\r\n\"later\": 1, \"pravel\": {\"version\": \"0.1.0\", \"hash\": \"x\"}}",
        )
        .unwrap();
        let mut plan = Plan::default();
        let entry = Entry::of("0.2.0", b"text");
        plan_record(&mut plan, &scratch.0, &[("pravel".to_owned(), entry)]).unwrap();
        plan.apply(&scratch.0).unwrap();
        let (_, map) = raw_record(&scratch.0).unwrap();
        assert_eq!(map.get("later"), Some(&json!(1)));
        let record = Record::read(&scratch.0);
        assert!(record.is_unchanged("pravel", b"text"));
        assert!(!record.is_unchanged("pravel", b"other"));
        assert!(!record.is_unchanged("pravel-orm", b"text"));
        let mut plan = Plan::default();
        let entry = Entry::of("0.2.0", b"text");
        plan_record(&mut plan, &scratch.0, &[("pravel".to_owned(), entry)]).unwrap();
        assert_eq!(format!("{plan:?}"), format!("{:?}", Plan::default()));
    }

    /// SK12: the names whose version is another in the lock file. A package that is not there, a name that pravel does
    /// not know and a missing lock file give nothing.
    #[test]
    fn sk12_what_is_outdated() {
        let scratch = Scratch::new("outdated");
        let entry = r#"{"version": "0.1.0", "hash": "x"}"#;
        let record = format!(
            r#"{{"pravel": {entry}, "pravel-orm": {entry}, "pravel-cache": {entry}, "serde": {entry}, "../x": {entry}}}"#
        );
        fs::write(scratch.0.join(RECORD), record).unwrap();
        let record = Record::read(&scratch.0);
        let lock = scratch.0.join("Cargo.lock");
        assert!(record.outdated(&lock).is_empty());
        let package = |name: &str, version: &str| {
            format!("[[package]]\r\nname = \"{name}\"\r\nversion = \"{version}\"\r\n\r\n")
        };
        let text = [
            package("pravel", "0.2.0"),
            package("pravel-orm", "0.1.0"),
            package("serde", "1.0.0"),
        ];
        fs::write(&lock, format!("version = 4\r\n{}", text.concat())).unwrap();
        assert_eq!(record.outdated(&lock), ["pravel"]);
    }

    /// SK6: the registry gets the text of this tool in its own version only; a folder the file of its repository.
    #[test]
    fn sk6_the_text_of_pravel() {
        let registry = |version: &str| Resolved {
            version: version.to_owned(),
            dir: PathBuf::from("/nowhere/pravel"),
            source: Some("registry+https://github.com/rust-lang/crates.io-index".to_owned()),
        };
        assert_eq!(pravel_offer(&registry(CLI)).unwrap().text, SKILL.as_bytes());
        assert_eq!(
            pravel_offer(&registry("9.9.9")).unwrap_err(),
            format!(
                "it needs pravel-cli 9.9.9, and this is {CLI}: cargo install --locked pravel-cli --version 9.9.9"
            )
        );
        let scratch = Scratch::new("source");
        let file = scratch.0.join("skills/pravel");
        fs::create_dir_all(&file).unwrap();
        fs::write(file.join("SKILL.md"), "from git").unwrap();
        let git = Resolved {
            version: "9.9.9".to_owned(),
            dir: scratch.0.join("crates").join("pravel"),
            source: Some("git+https://example.invalid/pravel".to_owned()),
        };
        assert_eq!(pravel_offer(&git).unwrap().text, b"from git");
    }

    /// AS2, 2.5: the packages are those that the chosen members depend on, not another version elsewhere in the graph.
    #[test]
    fn as2_the_dependencies_of_the_members() {
        let package = |name: &str, id: &str, version: &str| json!({"name": name, "id": id, "version": version, "manifest_path": format!("/r/{id}/Cargo.toml")});
        let metadata = json!({
            "packages": [
                package("shop", "shop", "0.1.0"),
                package("pravel-orm", "a", "0.1.0"),
                package("pravel-orm", "b", "0.2.0"),
                package("pravel", "p", "0.2.0"),
                package("serde", "s", "1.0.0"),
            ],
            "workspace_members": ["shop"],
            "resolve": {"nodes": [{"id": "shop", "deps": [{"pkg": "b"}, {"pkg": "s"}]}]},
        });
        let (found, notes) = resolved(&metadata.to_string(), &["shop"], None);
        assert!(notes.is_empty(), "{notes:?}");
        let names: Vec<&str> = found.keys().map(String::as_str).collect();
        assert_eq!(names, ["pravel", "pravel-orm"]);
        let orm = found.get("pravel-orm").unwrap();
        assert_eq!(orm.version, "0.2.0");
        assert_eq!(orm.dir, PathBuf::from("/r/b"));
        assert!(resolved("not json", &["shop"], None).0.is_empty());
    }

    /// SK10: the lines for people and the value for a program, exactly.
    #[test]
    fn sk10_the_text_and_the_json() {
        let report = Report {
            skills: vec![
                Outcome::new("pravel", State::Updated),
                Outcome {
                    command: Some("pravel update --skills pravel-orm --force".to_owned()),
                    ..Outcome::left(
                        "pravel-orm",
                        State::Kept,
                        "you changed it. To take the new text and keep yours as SKILL.md.old:"
                            .to_owned(),
                    )
                },
                Outcome::new("pravel-cache", State::Current),
                Outcome::new("pravel-auth", State::Current),
            ],
            agents_md: vec!["a new line".to_owned()],
            notes: Vec::new(),
        };
        assert_eq!(
            report.text(),
            "updated  .claude/skills/pravel/SKILL.md\n\
             kept     .claude/skills/pravel-orm/SKILL.md: you changed it. To take the new text and keep yours as SKILL.md.old:\n\
             \x20          pravel update --skills pravel-orm --force\n\
             the other 2 skills are up to date\n\
             a new AGENTS.md has these lines; add to yours what you want:\n\
             \x20 a new line\n\
             read the skills that changed again before you write code\n"
        );
        let value = report.json();
        assert_eq!(
            value.pointer("/skills/1"),
            Some(&json!({
                "name": "pravel-orm",
                "path": ".claude/skills/pravel-orm/SKILL.md",
                "state": "kept",
                "reason": "you changed it. To take the new text and keep yours as SKILL.md.old: pravel update --skills pravel-orm --force",
            }))
        );
        assert_eq!(
            value.pointer("/skills/0"),
            Some(
                &json!({"name": "pravel", "path": ".claude/skills/pravel/SKILL.md", "state": "updated"})
            )
        );
        assert_eq!(value.get("agents_md"), Some(&json!(["a new line"])));
    }

    /// S4: only a failure for something that is not here gets the advice to fetch, not every one with a note about
    /// offline mode.
    #[test]
    fn sk8_what_is_missing_offline() {
        let note = "note: offline mode (via `--offline`) can sometimes cause surprising resolution failures";
        for missing in [
            "attempting to make an HTTP request, but --offline was specified",
            "can't checkout from 'https://example.invalid/x': you are in the offline mode (--offline)",
            "no matching package named `x` found\nlocation searched: crates.io index",
        ] {
            assert!(is_missing_offline(missing), "{missing}");
        }
        for other in [
            "failed to load manifest for dependency `x`".to_owned(),
            format!("no matching package named `x` found\nlocation searched: /a/path\n{note}"),
        ] {
            assert!(!is_missing_offline(&other), "{other}");
        }
    }

    /// SK7: the new lines of an `AGENTS.md` that is as pravel wrote it, and nothing for one that the user changed.
    #[test]
    fn sk7_the_new_lines_of_agents_md() {
        let scratch = Scratch::new("agents");
        let new = agents::agents_md();
        let old: Vec<&str> = new.lines().filter(|l| !l.contains("--skills")).collect();
        let old = old.join("\r\n");
        fs::write(scratch.0.join(AGENTS), &old).unwrap();
        let record = Record(BTreeMap::from([(
            AGENTS.to_owned(),
            Entry::of("0.1.0", old.as_bytes()),
        )]));
        let lines = new_agent_lines(&scratch.0, &record);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("`pravel update --skills`"), "{lines:?}");
        assert_eq!(fs::read_to_string(scratch.0.join(AGENTS)).unwrap(), old);
        fs::write(scratch.0.join(AGENTS), "mine\n").unwrap();
        assert!(new_agent_lines(&scratch.0, &record).is_empty());
    }
}
