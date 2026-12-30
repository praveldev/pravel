//! What an application holds for AI assistants: `AGENTS.md`, `CLAUDE.md` and the skills of the pravel crates it uses.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::{
    cargo::Cargo,
    plan::{Plan, shown},
    project::Project,
    task::Task,
};

/// The skill of pravel, a copy of `skills/pravel/SKILL.md` of the repository: a published crate has its own folder only.
const SKILL: &str = include_str!("../assets/SKILL.md");

/// The folder of the skills in an application, where Claude Code finds them. `AGENTS.md` names it for other tools.
const SKILLS: &str = ".claude/skills";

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

/// Returns the path of the skill `name`, relative to the application.
fn skill_path(name: &str) -> PathBuf {
    [SKILLS, name, "SKILL.md"].iter().collect()
}

/// Tells whether `name` is an extension of pravel with a skill.
fn is_extension(name: &str) -> bool {
    name.strip_prefix("pravel-")
        .is_some_and(|short| EXTENSIONS.contains(&short))
}

/// Plans the files for assistants in a new application.
pub fn create(plan: &mut Plan) {
    plan.create("AGENTS.md", agents_md());
    plan.create("CLAUDE.md", "@AGENTS.md\n");
    plan.create(skill_path("pravel"), SKILL);
}

/// Returns the `AGENTS.md` of a new application.
fn agents_md() -> String {
    format!(
        r#"# Instructions for AI assistants

This is an application on [Pravel](https://github.com/praveldev/pravel), a Rust framework with the structure of NestJS.

**Read [{SKILLS}/pravel/SKILL.md]({SKILLS}/pravel/SKILL.md) before you write code.** It has a complete feature with its
test, which piece to use for what, and the compiler messages with their fixes. Before you use an extension such as
`pravel-orm`, read `{SKILLS}/pravel-orm/SKILL.md`; `pravel add` puts it there.

## Commands

| To | Run |
|---|---|
| See what is there: modules, classes, routes | `pravel info --json`, which builds nothing |
| Add a feature | `pravel generate resource cats` |
| Add a part of it | `pravel generate module\|controller\|service cats`, `pravel generate provider\|guard <name> cats` |
| Add or remove a dependency | `pravel add <package>`, `pravel remove <package>` |
| Run it | `pravel start`, with `--watch` to restart after a change |
| Check a change | `pravel format`, then `pravel check --json`: format, lint and tests in one result |

## Rules

- Generate files with the command: it also lists the class in its module. A controller that no module lists compiles and
  has no routes.
- One folder in `src/` for each feature. The controller receives, the service decides, a guard refuses.
- A feature uses another one through its module: `exports` there, `imports` here. A missing provider is a compile error
  that names the type. Fix the first error and build again.
- `src/main.rs` keeps `#[pravel::main]`; `#[tokio::main]` does not start an application.
- Every feature has a test in `tests/`. A change is done when `pravel check --json` prints `"ok":true`.
"#
    )
}

/// Tells whether `add` names an extension with a skill.
pub fn may_bring_a_skill(task: &Task) -> bool {
    let named = |text: &String| is_extension(text.split('@').next().unwrap_or(text));
    task.dependencies.iter().any(named)
}

/// Copies the skills of the extensions that the package uses from their sources, after `add`. Does nothing in an
/// application without the skill of pravel, and leaves a skill that exists as it is. Tells `out` about each new file. A
/// problem is told too and is no failure: the dependency is there already.
pub fn add_skills(cargo: &Cargo, cwd: &Path, app: Option<&str>, out: &mut dyn Write) {
    if let Err(error) = copy_skills(cargo, cwd, app, out) {
        writeln!(
            out,
            "note: the skills for AI assistants were not updated: {error}"
        )
        .ok();
    }
}

/// Does the work of [`add_skills`]. Fails when Cargo cannot read the project or a file cannot be written.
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
    let missing: Vec<&str> = package
        .dependencies
        .iter()
        .map(|(name, _)| name.as_str())
        .filter(|name| is_extension(name) && !root.join(skill_path(name)).exists())
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    // The graph has the folder of every dependency, also of one from crates.io.
    let sources = folders(&cargo.metadata(cwd, true)?, &missing);
    let mut plan = Plan::default();
    for (name, folder) in sources {
        // An older version of an extension may have no skill.
        if let Ok(skill) = fs::read(folder.join("skills").join(&name).join("SKILL.md")) {
            plan.create(skill_path(&name), skill);
        }
    }
    plan.apply(root)?;
    for (path, _) in plan.creates() {
        writeln!(out, "created  {}", shown(path)).ok();
    }
    Ok(())
}

/// Returns the folders of the packages `names` in the output of `cargo metadata`, each name once.
fn folders(metadata: &str, names: &[&str]) -> Vec<(String, PathBuf)> {
    let metadata: Value = serde_json::from_str(metadata).unwrap_or_default();
    let packages = metadata.get("packages").and_then(Value::as_array);
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    for package in packages.into_iter().flatten() {
        let text = |key: &str| package.get(key).and_then(Value::as_str);
        if let (Some(name), Some(manifest)) = (text("name"), text("manifest_path"))
            && names.contains(&name)
            && !found.iter().any(|(known, _)| known == name)
            && let Some(folder) = Path::new(manifest).parent()
        {
            found.push((name.to_owned(), folder.to_path_buf()));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AS1: the skill in this crate is the one of the repository.
    #[test]
    fn as1_the_skill_is_the_one_of_the_repository() {
        let original = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills/pravel/SKILL.md");
        let original = fs::read_to_string(original).unwrap();
        assert!(
            original == SKILL,
            "copy skills/pravel/SKILL.md to crates/cli/assets/SKILL.md"
        );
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

    /// AS2: the folder of a dependency is the one of its manifest, and packages nobody asked for are left out.
    #[test]
    fn as2_the_folders_of_the_dependencies() {
        let metadata = r#"{"packages": [
            {"name": "serde", "manifest_path": "/r/serde/Cargo.toml"},
            {"name": "pravel-orm", "manifest_path": "/r/pravel-orm-0.2.0/Cargo.toml"}
        ]}"#;
        let expected = (
            "pravel-orm".to_owned(),
            PathBuf::from("/r/pravel-orm-0.2.0"),
        );
        assert_eq!(
            folders(metadata, &["pravel-orm", "pravel-cache"]),
            [expected]
        );
        assert!(folders("not json", &["pravel-orm"]).is_empty());
    }
}
