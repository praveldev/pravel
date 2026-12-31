//! What `pravel add` copies for AI assistants (rule AS2) and what `pravel update --skills` does with it (rules SK1 to
//! SK13), with the real Cargo and packages without dependencies.

// Clippy allows `unwrap` in test functions only, not in the helpers they share.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::{Value, json};

/// A folder with an application and a copy of pravel that has empty crates. It is removed when the test ends.
struct Sandbox(PathBuf);

impl Sandbox {
    /// Creates the application with `pravel new` and makes it use the copy of pravel.
    fn new(test: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("pravel-agents-{test}-{}", std::process::id()));
        fs::remove_dir_all(&root).ok();
        fs::create_dir_all(&root).unwrap();
        let sandbox = Self(root);
        for (folder, name) in [
            ("repository/crates/pravel", "pravel"),
            ("repository/extensions/orm", "pravel-orm"),
            ("repository/extensions/cache", "pravel-cache"),
            ("other", "pravel-other"),
        ] {
            // `pravel new` writes the skill of its own version, so the framework has the same one.
            let version = match name {
                "pravel" => env!("CARGO_PKG_VERSION"),
                _ => "0.1.0",
            };
            sandbox.write(
                &format!("{folder}/Cargo.toml"),
                &format!(
                    "[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2024\"\n\n[workspace]\n"
                ),
            );
            sandbox.write(&format!("{folder}/src/lib.rs"), "");
            sandbox.write(
                &format!("{folder}/skills/{name}/SKILL.md"),
                &format!("the skill of {name}\n"),
            );
        }
        sandbox.write(
            "repository/skills/pravel/SKILL.md",
            "the skill of the repository\n",
        );
        sandbox.pravel("", &["new", "shop"]);
        sandbox.write(
            "shop/Cargo.toml",
            "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\npravel = { path = \"../repository/crates/pravel\" }\n",
        );
        sandbox
    }

    /// Writes a file and the folders it is in.
    fn write(&self, file: &str, content: &str) {
        let path = self.0.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    /// Returns the path of a skill in the application.
    fn skill(&self, name: &str) -> PathBuf {
        let skills = Path::new("shop/.claude/skills");
        self.0.join(skills).join(name).join("SKILL.md")
    }

    /// Runs `pravel` in `dir`, which must succeed, and returns what it printed on standard output.
    fn pravel(&self, dir: &str, args: &[&str]) -> String {
        let (code, stdout, stderr) = self.try_pravel(dir, args);
        assert_eq!(code, 0, "{args:?}: {stderr}");
        stdout
    }

    /// Runs `pravel` in `dir` and returns its exit code, standard output and standard error.
    fn try_pravel(&self, dir: &str, args: &[&str]) -> (i32, String, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_pravel"))
            .args(args)
            .current_dir(self.0.join(dir))
            .env("CARGO", env!("CARGO"))
            .env("CARGO_NET_OFFLINE", "true")
            .output()
            .unwrap();
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    /// Reads a file below the sandbox.
    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.0.join(file)).unwrap()
    }

    /// Returns the record of the application.
    fn record(&self) -> Value {
        serde_json::from_str(&self.read("shop/.claude/skills/.pravel.json")).unwrap()
    }

    /// Writes a new text into the skill of a package of the copy of pravel.
    fn release(&self, name: &str, text: &str) {
        let folder = match name.strip_prefix("pravel-") {
            Some(short) => format!("repository/extensions/{short}/skills/{name}"),
            None => "repository/skills/pravel".to_owned(),
        };
        self.write(&format!("{folder}/SKILL.md"), text);
    }

    /// Returns every file of `.claude` in the application with its content.
    fn claude(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut found = Vec::new();
        let mut folders = vec![self.0.join("shop/.claude")];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                match path.is_dir() {
                    true => folders.push(path),
                    false => found.push((path.clone(), fs::read(path).unwrap())),
                }
            }
        }
        found.sort();
        found
    }
}

impl Drop for Sandbox {
    /// Removes the folder.
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

/// AS2: the skill of an extension comes with it, and one that the user changed stays.
#[test]
fn as2_add_copies_the_skill_of_an_extension() {
    let sandbox = Sandbox::new("copies");
    let stdout = sandbox.pravel("shop", &["add", "pravel-orm"]);
    assert_eq!(stdout, "created  .claude/skills/pravel-orm/SKILL.md\n");
    let skill = sandbox.skill("pravel-orm");
    assert_eq!(
        fs::read_to_string(&skill).unwrap(),
        "the skill of pravel-orm\n"
    );
    fs::write(&skill, "mine\n").unwrap();
    let stdout = sandbox.pravel("shop", &["add", "pravel-orm", "pravel-cache"]);
    assert_eq!(stdout, "created  .claude/skills/pravel-cache/SKILL.md\n");
    assert_eq!(fs::read_to_string(&skill).unwrap(), "mine\n");
}

/// AS2: a package that is not of pravel brings no instructions, whatever it is called.
#[test]
fn as2_a_foreign_package_brings_no_skill() {
    let sandbox = Sandbox::new("foreign");
    let stdout = sandbox.pravel("shop", &["add", "pravel-other", "--path", "../other"]);
    assert_eq!(stdout, "");
    assert!(!sandbox.skill("pravel-other").exists());
}

/// AS2: whoever deleted the skill of pravel does not get others.
#[test]
fn as2_nothing_is_copied_without_the_skill_of_pravel() {
    let sandbox = Sandbox::new("without");
    fs::remove_dir_all(sandbox.0.join("shop/.claude")).unwrap();
    assert_eq!(sandbox.pravel("shop", &["add", "pravel-orm"]), "");
    assert!(!sandbox.0.join("shop/.claude").exists());
}

/// SK1: `new` and `add` record what they wrote, keep the keys they do not know, and `add` records only what it created.
#[test]
fn sk1_the_record_of_new_and_add() {
    let sandbox = Sandbox::new("record");
    let record = sandbox.record();
    assert_eq!(record["pravel"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(record["pravel"]["hash"].as_str().unwrap().len(), 16);
    assert!(record["AGENTS.md"]["hash"].is_string(), "{record}");
    let mut record = record;
    record["later"] = json!(true);
    sandbox.write("shop/.claude/skills/.pravel.json", &record.to_string());
    sandbox.pravel("shop", &["add", "pravel-orm"]);
    let record = sandbox.record();
    assert_eq!(record["later"], true);
    assert_eq!(record["pravel-orm"]["version"], "0.1.0");
}

/// SK3, SK10, SK11: an unchanged skill is updated, also with the line ends of Windows; a changed one is kept and says
/// what to run; a second run changes nothing.
#[test]
fn sk3_updates_what_the_user_did_not_change() {
    let sandbox = Sandbox::new("states");
    sandbox.pravel("shop", &["add", "pravel-orm", "pravel-cache"]);
    let skill = sandbox.skill("pravel-orm");
    fs::write(&skill, "the skill of pravel-orm\r\n").unwrap();
    fs::write(sandbox.skill("pravel-cache"), "mine\n").unwrap();
    sandbox.release("pravel-orm", "new orm\n");
    sandbox.release("pravel-cache", "new cache\n");
    let stdout = sandbox.pravel("shop", &["update", "--skills"]);
    assert_eq!(
        stdout,
        "updated  .claude/skills/pravel/SKILL.md\n\
         kept     .claude/skills/pravel-cache/SKILL.md: you changed it. To take the new text and keep yours as SKILL.md.old:\n\
         \x20          pravel update --skills pravel-cache --force\n\
         updated  .claude/skills/pravel-orm/SKILL.md\n\
         read the skills that changed again before you write code\n"
    );
    assert_eq!(fs::read_to_string(&skill).unwrap(), "new orm\n");
    assert_eq!(
        fs::read_to_string(sandbox.skill("pravel-cache")).unwrap(),
        "mine\n"
    );
    assert_eq!(
        fs::read_to_string(sandbox.skill("pravel")).unwrap(),
        "the skill of the repository\n"
    );
    let before = sandbox.claude();
    let stdout = sandbox.pravel("shop", &["update", "--skills", "pravel", "pravel-orm"]);
    assert_eq!(stdout, "all 2 skills are up to date\n");
    assert_eq!(sandbox.claude(), before);
}

/// 2.2: without a record, a skill with the new text gets one, any other is kept, and a missing one is created.
#[test]
fn sk3_a_project_without_a_record() {
    let sandbox = Sandbox::new("old");
    sandbox.pravel("shop", &["add", "pravel-orm", "pravel-cache"]);
    fs::remove_file(sandbox.0.join("shop/.claude/skills/.pravel.json")).unwrap();
    fs::remove_dir_all(sandbox.0.join("shop/.claude/skills/pravel")).unwrap();
    sandbox.release("pravel-cache", "new cache\n");
    let stdout = sandbox.pravel("shop", &["update", "--skills", "--json"]);
    assert_eq!(stdout.lines().count(), 1, "{stdout}");
    let result: Value = serde_json::from_str(&stdout).unwrap();
    let states: Vec<(&str, &str)> = result["skills"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| {
            (
                one["name"].as_str().unwrap(),
                one["state"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        states,
        [
            ("pravel", "created"),
            ("pravel-cache", "kept"),
            ("pravel-orm", "current"),
        ]
    );
    assert!(
        result["skills"][1]["reason"]
            .as_str()
            .unwrap()
            .starts_with("pravel does not know whether you changed it"),
        "{result}"
    );
    let record = sandbox.record();
    assert!(record["pravel-orm"].is_object(), "{record}");
    assert!(record.get("pravel-cache").is_none(), "{record}");
}

/// SK4: `--force` moves a changed skill to `SKILL.md.old`, and is refused when that exists, before anything changes.
#[test]
fn sk4_force_keeps_the_text_of_the_user() {
    let sandbox = Sandbox::new("force");
    sandbox.pravel("shop", &["add", "pravel-orm"]);
    let skill = sandbox.skill("pravel-orm");
    let old = skill.with_file_name("SKILL.md.old");
    fs::write(&skill, "mine\n").unwrap();
    sandbox.release("pravel-orm", "new orm\n");
    let stdout = sandbox.pravel("shop", &["update", "--skills", "pravel-orm", "--force"]);
    assert_eq!(
        stdout,
        "updated  .claude/skills/pravel-orm/SKILL.md, and yours is SKILL.md.old\n\
         read the skills that changed again before you write code; copy what you still need from SKILL.md.old beside them\n"
    );
    assert_eq!(fs::read_to_string(&skill).unwrap(), "new orm\n");
    assert_eq!(fs::read_to_string(&old).unwrap(), "mine\n");
    fs::write(&skill, "mine again\n").unwrap();
    let stdout = sandbox.pravel("shop", &["update", "--skills", "pravel-orm"]);
    assert!(stdout.contains("SKILL.md.old is there already"), "{stdout}");
    let before = sandbox.claude();
    let args = ["update", "--skills", "pravel", "pravel-orm", "--force"];
    let (code, stdout, stderr) = sandbox.try_pravel("shop", &args);
    assert_eq!((code, stdout.as_str()), (1, ""));
    assert!(stderr.contains("SKILL.md.old` already exists"), "{stderr}");
    assert_eq!(sandbox.claude(), before);
}

/// SK5, SK9, SK11: wrong arguments give exit code 2, a name that is no skill here gives 1, and nothing is written.
#[test]
fn sk5_messages_and_exit_codes() {
    let sandbox = Sandbox::new("usage");
    let before = sandbox.claude();
    let (code, _, stderr) = sandbox.try_pravel("shop", &["update"]);
    assert_eq!(code, 2);
    assert!(
        stderr.starts_with(
            "error: only the skills for AI assistants can be updated: `pravel update --skills`."
        ),
        "{stderr}"
    );
    let (code, _, stderr) = sandbox.try_pravel("shop", &["update", "--skills", "--force"]);
    assert_eq!(code, 2);
    assert!(
        stderr.contains("`--force` needs the names of the skills"),
        "{stderr}"
    );
    let (code, _, stderr) = sandbox.try_pravel("shop", &["update", "--skills", "../x"]);
    assert_eq!(code, 1);
    assert_eq!(
        stderr,
        "error: `../x` is not a skill of this application. Choose from: pravel\n"
    );
    let args = ["update", "--skills", "pravel-orm", "--json"];
    let (code, stdout, _) = sandbox.try_pravel("shop", &args);
    assert_eq!(code, 1);
    let result: Value = serde_json::from_str(&stdout).unwrap();
    assert!(result["error"].is_string(), "{result}");
    assert_eq!(sandbox.claude(), before);
}

/// 2.4: the skill of an extension that is no dependency any more stays, with a note.
#[test]
fn sk3_the_skill_of_a_removed_extension() {
    let sandbox = Sandbox::new("unused");
    sandbox.pravel("shop", &["add", "pravel-orm"]);
    sandbox.pravel("shop", &["remove", "pravel-orm"]);
    let stdout = sandbox.pravel("shop", &["update", "--skills"]);
    assert!(
        stdout.contains(
            "unused   .claude/skills/pravel-orm/SKILL.md: the application does not depend on pravel-orm any more: delete .claude/skills/pravel-orm if nothing in it is yours\n"
        ),
        "{stdout}"
    );
    assert!(sandbox.skill("pravel-orm").is_file());
}

/// SK8: a dependency that is not on this machine stops the command before anything is written.
#[test]
fn sk8_a_dependency_that_is_not_here() {
    let sandbox = Sandbox::new("offline");
    let manifest = sandbox.read("shop/Cargo.toml");
    sandbox.write(
        "shop/Cargo.toml",
        &format!("{manifest}pravel-never-published-by-anybody = \"=9.9.9\"\n"),
    );
    let before = sandbox.claude();
    let (code, _, stderr) = sandbox.try_pravel("shop", &["update", "--skills"]);
    assert_eq!(code, 1);
    assert!(
        stderr.starts_with("error: the dependencies are not on this machine yet. Run `cargo fetch`, then this again: "),
        "{stderr}"
    );
    assert_eq!(sandbox.claude(), before);
}

/// SK2: in a workspace with the skills at its root, the extensions of all members count, from a member and from the
/// root, which is in no package.
#[test]
fn sk2_a_workspace() {
    let sandbox = Sandbox::new("workspace");
    sandbox.write(
        "shop/Cargo.toml",
        "[workspace]\nmembers = [\"api\", \"worker\"]\nresolver = \"3\"\n",
    );
    for (member, extension) in [("api", "orm"), ("worker", "cache")] {
        sandbox.write(
            &format!("shop/{member}/Cargo.toml"),
            &format!(
                "[package]\nname = \"{member}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\npravel = {{ path = \"../../repository/crates/pravel\" }}\npravel-{extension} = {{ path = \"../../repository/extensions/{extension}\" }}\n"
            ),
        );
        sandbox.write(&format!("shop/{member}/src/lib.rs"), "");
    }
    let stdout = sandbox.pravel("shop/api", &["update", "--skills"]);
    assert!(
        stdout.contains("created  .claude/skills/pravel-orm/SKILL.md\n"),
        "{stdout}"
    );
    assert!(sandbox.skill("pravel-cache").is_file());
    assert!(!sandbox.0.join("shop/api/.claude").exists());
    let stdout = sandbox.pravel("shop", &["update", "--skills"]);
    assert_eq!(stdout, "all 3 skills are up to date\n");
}

/// SK12, SK13: `info` and `add` say which skills are older than the versions in `Cargo.lock`, and nothing otherwise.
#[test]
fn sk12_info_and_add_tell_about_old_skills() {
    let sandbox = Sandbox::new("told");
    let stdout = sandbox.pravel("shop", &["add", "pravel-orm"]);
    assert!(!stdout.contains("out of date"), "{stdout}");
    let info = sandbox.pravel("shop", &["info", "--json"]);
    assert!(!info.contains("skills_outdated"), "{info}");
    let mut record = sandbox.record();
    record["pravel-orm"]["version"] = json!("0.0.1");
    sandbox.write("shop/.claude/skills/.pravel.json", &record.to_string());
    let skill = sandbox.skill("pravel-orm");
    let written = fs::read(&skill).unwrap();
    for changed in [Some("mine\n"), None] {
        match changed {
            Some(text) => fs::write(&skill, text).unwrap(),
            None => fs::remove_file(&skill).unwrap(),
        }
        let info = sandbox.pravel("shop", &["info", "--json"]);
        assert!(!info.contains("skills_outdated"), "{info}");
    }
    fs::write(&skill, written).unwrap();
    let line = "skills for AI assistants are out of date (pravel-orm): pravel update --skills\n";
    let info: Value = serde_json::from_str(&sandbox.pravel("shop", &["info", "--json"])).unwrap();
    assert_eq!(info["skills_outdated"], json!(["pravel-orm"]));
    assert!(sandbox.pravel("shop", &["info"]).ends_with(line));
    let stdout = sandbox.pravel("shop", &["add", "pravel-cache"]);
    assert_eq!(
        stdout,
        format!("created  .claude/skills/pravel-cache/SKILL.md\n{line}")
    );
}

/// A skill that is a link stays one and is not written through, and `--force` keeps the link as `SKILL.md.old`.
#[cfg(unix)]
#[test]
fn sk4_a_link_is_kept() {
    let sandbox = Sandbox::new("link");
    sandbox.pravel("shop", &["add", "pravel-orm"]);
    sandbox.write("elsewhere.md", "the skill of pravel-orm\n");
    let skill = sandbox.skill("pravel-orm");
    fs::remove_file(&skill).unwrap();
    std::os::unix::fs::symlink(sandbox.0.join("elsewhere.md"), &skill).unwrap();
    sandbox.release("pravel-orm", "new orm\n");
    let stdout = sandbox.pravel("shop", &["update", "--skills", "pravel-orm"]);
    assert!(stdout.contains("it is a link"), "{stdout}");
    sandbox.pravel("shop", &["update", "--skills", "pravel-orm", "--force"]);
    assert_eq!(sandbox.read("elsewhere.md"), "the skill of pravel-orm\n");
    assert_eq!(fs::read_to_string(&skill).unwrap(), "new orm\n");
    assert!(skill.with_file_name("SKILL.md.old").is_symlink());
}

/// An ordinary package in a project with a record: `add` says and returns what it did before, also when Cargo fails.
#[test]
fn sk13_add_of_an_ordinary_package() {
    let sandbox = Sandbox::new("ordinary");
    let before = sandbox.claude();
    let args = ["add", "pravel-other", "--path", "../other"];
    let (code, stdout, stderr) = sandbox.try_pravel("shop", &args);
    assert_eq!((code, stdout.as_str()), (0, ""), "{stderr}");
    let args = ["add", "gone", "--path", "../nowhere"];
    let (code, stdout, stderr) = sandbox.try_pravel("shop", &args);
    assert_eq!((code, stdout.as_str()), (101, ""), "{stderr}");
    assert!(stderr.contains("nowhere"), "{stderr}");
    assert_eq!(sandbox.claude(), before);
}

/// Returns the states of the skills in the JSON of `update --skills`, with their names.
fn states(result: &Value) -> Vec<(String, String)> {
    let skills = result["skills"].as_array().unwrap();
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    skills
        .iter()
        .map(|one| (text(&one["name"]), text(&one["state"])))
        .collect()
}

/// S5, SK2: of two versions of an extension in a workspace, `-p` takes that of the package; without it the answer says
/// which was taken. A skill without a text is `skipped`.
#[test]
fn sk2_two_versions_and_a_package() {
    let sandbox = Sandbox::new("versions");
    sandbox.write(
        "repository/next/orm/Cargo.toml",
        "[package]\nname = \"pravel-orm\"\nversion = \"0.2.0\"\nedition = \"2024\"\n\n[workspace]\n",
    );
    sandbox.write("repository/next/orm/src/lib.rs", "");
    sandbox.write("repository/next/orm/skills/pravel-orm/SKILL.md", "next\n");
    fs::remove_dir_all(sandbox.0.join("repository/extensions/cache/skills")).unwrap();
    sandbox.write(
        "shop/Cargo.toml",
        "[workspace]\nmembers = [\"api\", \"worker\"]\nresolver = \"3\"\n",
    );
    for (member, orm) in [("api", "extensions/orm"), ("worker", "next/orm")] {
        sandbox.write(
            &format!("shop/{member}/Cargo.toml"),
            &format!(
                "[package]\nname = \"{member}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\npravel = {{ path = \"../../repository/crates/pravel\" }}\npravel-orm = {{ path = \"../../repository/{orm}\" }}\npravel-cache = {{ path = \"../../repository/extensions/cache\" }}\n"
            ),
        );
        sandbox.write(&format!("shop/{member}/src/lib.rs"), "");
    }
    let run = |args: &[&str]| -> Value {
        let mut all = vec!["update", "--skills", "--json"];
        all.extend(args);
        serde_json::from_str(&sandbox.pravel("shop", &all)).unwrap()
    };
    let result = run(&["-p", "worker"]);
    assert_eq!(
        sandbox.read("shop/.claude/skills/pravel-orm/SKILL.md"),
        "next\n"
    );
    let expected = [
        ("pravel", "updated"),
        ("pravel-cache", "skipped"),
        ("pravel-orm", "created"),
    ];
    let expected = expected.map(|(name, state)| (name.to_owned(), state.to_owned()));
    assert_eq!(states(&result), expected, "{result}");
    assert!(
        !result["notes"].to_string().contains("uses pravel-orm"),
        "{result}"
    );
    run(&["-p", "api"]);
    assert_eq!(
        sandbox.read("shop/.claude/skills/pravel-orm/SKILL.md"),
        "the skill of pravel-orm\n"
    );
    let result = run(&[]);
    let notes = result["notes"].to_string();
    assert!(
        notes.contains("the workspace uses pravel-orm 0.1.0 and 0.2.0: the skill is the one of "),
        "{result}"
    );
}

/// S2: a record with the markers of a conflict stops `update`, with the file and what to do, and nothing changes;
/// `info` and `add` go on.
#[test]
fn sk1_a_record_with_a_conflict() {
    let sandbox = Sandbox::new("conflict");
    let record = "<<<<<<< ours\n{}\n=======\n{}\n>>>>>>> theirs\n";
    sandbox.write("shop/.claude/skills/.pravel.json", record);
    sandbox.release("pravel", "new\n");
    let before = sandbox.claude();
    let (code, _, stderr) = sandbox.try_pravel("shop", &["update", "--skills"]);
    assert_eq!(code, 1);
    assert!(
        stderr.starts_with("error: `.claude/skills/.pravel.json` does not read as a record: ")
            && stderr.contains("conflict markers"),
        "{stderr}"
    );
    assert_eq!(sandbox.claude(), before);
    sandbox.pravel("shop", &["info"]);
    let stdout = sandbox.pravel("shop", &["add", "pravel-orm"]);
    assert!(
        stdout.starts_with(
            "note: the skills for AI assistants were not updated: `.claude/skills/.pravel.json`"
        ),
        "{stdout}"
    );
    assert_eq!(sandbox.claude(), before);
}

/// S4: a manifest that Cargo refuses is told as Cargo tells it, without the advice to fetch.
#[test]
fn sk8_another_failure_of_cargo() {
    let sandbox = Sandbox::new("broken");
    let manifest = sandbox.read("shop/Cargo.toml");
    sandbox.write(
        "shop/Cargo.toml",
        &format!("{manifest}gone = {{ path = \"../nowhere\" }}\n"),
    );
    let (code, _, stderr) = sandbox.try_pravel("shop", &["update", "--skills"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("nowhere"), "{stderr}");
    assert!(!stderr.contains("cargo fetch"), "{stderr}");
}

/// S4: when the run writes `Cargo.lock`, as after a version was raised, the answer says so.
#[test]
fn sk8_a_lock_file_that_is_written() {
    let sandbox = Sandbox::new("lock");
    sandbox.pravel("shop", &["add", "pravel-orm"]);
    let manifest = sandbox.read("repository/extensions/orm/Cargo.toml");
    sandbox.write(
        "repository/extensions/orm/Cargo.toml",
        &manifest.replace("0.1.0", "0.1.1"),
    );
    let note = "note: Cargo.lock was written to match Cargo.toml, as a build would do\n";
    let stdout = sandbox.pravel("shop", &["update", "--skills"]);
    assert!(stdout.contains(note), "{stdout}");
    assert!(sandbox.read("shop/Cargo.lock").contains("0.1.1"));
    let stdout = sandbox.pravel("shop", &["update", "--skills"]);
    assert!(!stdout.contains(note), "{stdout}");
}

/// Makes `link` a junction, or elsewhere a symbolic link, to the folder `target`.
fn link_folder(target: &Path, link: &Path) {
    // `mklink` reads a `/` as the start of an option.
    let link: PathBuf = link.components().collect();
    let link = link.as_path();
    #[cfg(windows)]
    {
        let status = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([link, target])
            .output()
            .unwrap()
            .status;
        assert!(status.success());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}

/// Removes a link to a folder and not what it leads to.
fn unlink_folder(link: &Path) {
    #[cfg(windows)]
    fs::remove_dir(link).unwrap();
    #[cfg(unix)]
    fs::remove_file(link).unwrap();
}

/// M1: nothing is written through a linked folder, which on Windows is a junction. The folder of one skill keeps it,
/// without an offer of `--force`.
#[test]
fn sk4_a_linked_folder_of_a_skill() {
    let sandbox = Sandbox::new("junction");
    sandbox.pravel("shop", &["add", "pravel-orm"]);
    sandbox.write("outside/SKILL.md", "outside\n");
    let folder = sandbox.0.join("shop/.claude/skills/pravel-orm");
    fs::remove_dir_all(&folder).unwrap();
    link_folder(&sandbox.0.join("outside"), &folder);
    let args = ["update", "--skills", "pravel-orm", "--force"];
    let stdout = sandbox.pravel("shop", &args);
    assert_eq!(
        stdout,
        "kept     .claude/skills/pravel-orm/SKILL.md: `.claude/skills/pravel-orm` is a link, and pravel writes nothing through a link\n"
    );
    assert_eq!(sandbox.read("outside/SKILL.md"), "outside\n");
    assert!(!sandbox.0.join("outside/SKILL.md.old").exists());
    fs::remove_file(sandbox.0.join("outside/SKILL.md")).unwrap();
    let stdout = sandbox.pravel("shop", &["add", "pravel-orm"]);
    assert!(
        stdout.contains("note: `.claude/skills/pravel-orm` is a link"),
        "{stdout}"
    );
    assert!(!sandbox.0.join("outside/SKILL.md").exists());
    unlink_folder(&folder);
}

/// M1: a linked `.claude` or `.claude/skills` stops `update`, and `add` writes no skill there.
#[test]
fn sk4_a_linked_folder_of_all_skills() {
    for (test, linked) in [
        ("linked-claude", ".claude"),
        ("linked-skills", ".claude/skills"),
    ] {
        let sandbox = Sandbox::new(test);
        let folder = sandbox.0.join("shop").join(linked);
        let outside = sandbox.0.join("outside");
        fs::rename(&folder, &outside).unwrap();
        link_folder(&outside, &folder);
        let before = sandbox.claude();
        let (code, _, stderr) = sandbox.try_pravel("shop", &["update", "--skills"]);
        assert_eq!(code, 1);
        assert!(
            stderr.starts_with(&format!("error: `{linked}` is a link")),
            "{stderr}"
        );
        let stdout = sandbox.pravel("shop", &["add", "pravel-orm"]);
        assert!(
            stdout.contains(&format!("`{linked}` is a link")),
            "{stdout}"
        );
        assert_eq!(sandbox.claude(), before);
        unlink_folder(&folder);
    }
}
