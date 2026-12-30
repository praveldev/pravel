//! What `pravel add` copies for AI assistants (rule AS2), with the real Cargo and packages without dependencies.

// Clippy allows `unwrap` in test functions only, not in the helpers they share.
#![allow(clippy::unwrap_used)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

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
            sandbox.write(
                &format!("{folder}/Cargo.toml"),
                &format!(
                    "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n"
                ),
            );
            sandbox.write(&format!("{folder}/src/lib.rs"), "");
            sandbox.write(
                &format!("{folder}/skills/{name}/SKILL.md"),
                &format!("the skill of {name}\n"),
            );
        }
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
        let output = Command::new(env!("CARGO_BIN_EXE_pravel"))
            .args(args)
            .current_dir(self.0.join(dir))
            .env("CARGO", env!("CARGO"))
            .env("CARGO_NET_OFFLINE", "true")
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {error}");
        String::from_utf8(output.stdout).unwrap()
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
