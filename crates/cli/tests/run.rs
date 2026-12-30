//! Runs the `pravel` binary on a stand-in for Cargo: the commands that start, build and test a project, the arguments
//! they give to Cargo, and the watcher with the application it restarts. No real build happens (CR-a to CR-f).
//!
//! The stand-in is a shell script that logs its arguments. Every test has a folder of its own in the system's
//! temporary folder, and the processes it starts are ended before the folder is removed.
#![cfg(unix)]
// Clippy allows `unwrap` in test functions only, not in the helpers they share.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use std::{
    fs::{self, File},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime},
};

use serde_json::json;

/// The stand-in for Cargo. It logs its arguments; `metadata` prints a file, `build` exits with the code in
/// `build-exit`, `run` is an application that notes its end when it is asked to stop (when the file `serve` exists, else
/// it ends at once), `tauri` is passed to `cargo-tauri` on `PATH` as Cargo does, and the rest exits with `code`.
const STAND_IN: &str = r#"#!/bin/sh
D="$FAKE_DIR"
echo "$*" >> "$D/log"
echo "$(pwd) target=$CARGO_TARGET_DIR" >> "$D/where"
case "$1" in
tauri) exec cargo-tauri "$@" ;;
metadata) cat "$D/metadata.json" ;;
build|test)
  echo "$1 $$" >> "$D/calls"
  [ -f "$D/on-build" ] && . "$D/on-build"
  [ -f "$D/hang" ] && { echo $$ > "$D/hung-pid"; exec sleep 300; }
  exit "$(cat "$D/build-exit" 2>/dev/null || cat "$D/code" 2>/dev/null || echo 0)" ;;
run)
  [ -f "$D/serve" ] || exit "$(cat "$D/code" 2>/dev/null || echo 0)"
  n=$(cat "$D/runs" 2>/dev/null || echo 0); n=$((n+1)); echo $n > "$D/runs"
  trap 'sleep "$(cat "$D/slow" 2>/dev/null || echo 0)"; echo bye > "$D/term-'$n'"; exit 0' TERM
  echo $$ > "$D/pid-$n"
  if read x; then echo line > "$D/stdin-$n"; else echo eof > "$D/stdin-$n"; fi
  while :; do sleep 0.05; done ;;
*) exit "$(cat "$D/code" 2>/dev/null || echo 0)" ;;
esac
"#;

/// A project of two packages and a stand-in for Cargo, in a folder that is removed at the end.
struct Fixture {
    /// The folder.
    dir: PathBuf,
    /// The processes of `pravel` that were started and are still to end.
    children: Vec<Child>,
}

impl Fixture {
    /// Creates the folder with the stand-in and the metadata of a workspace with the packages `app` (a binary) and `lib`.
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pravel-run-{test}-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        for folder in ["app/src", "lib/src", "extra/src"] {
            fs::create_dir_all(dir.join(folder)).unwrap();
        }
        fs::write(dir.join("app/src/main.rs"), "fn main() {}\n").unwrap();
        fs::write(dir.join("lib/src/lib.rs"), "\n").unwrap();
        fs::write(dir.join("extra/src/lib.rs"), "\n").unwrap();
        let program = dir.join("cargo");
        fs::write(&program, STAND_IN).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let fixture = Self {
            dir,
            children: Vec::new(),
        };
        fixture.metadata(json!([{"name": "lib", "path": fixture.dir.join("lib")}]));
        fixture
    }

    /// Writes the metadata the stand-in prints: `app` depends on `lib`; `dependencies` are those of `app`.
    fn metadata(&self, dependencies: serde_json::Value) {
        self.metadata_of(dependencies, &["lib"]);
    }

    /// Writes the metadata the stand-in prints, with `uses` as the packages `app` depends on. `extra` is a member too.
    fn metadata_of(&self, dependencies: serde_json::Value, uses: &[&str]) {
        let package = |name: &str, kind: &str, deps: serde_json::Value| {
            json!({
                "name": name, "id": format!("{name} 0.1.0"), "source": null, "default_run": null,
                "manifest_path": self.dir.join(name).join("Cargo.toml"),
                "targets": [{"name": name, "kind": [kind], "src_path": self.dir.join(name).join("src").join(if kind == "bin" { "main.rs" } else { "lib.rs" })}],
                "dependencies": deps,
            })
        };
        let metadata = json!({
            "workspace_root": self.dir,
            "workspace_members": ["app 0.1.0", "lib 0.1.0", "extra 0.1.0"],
            "packages": [
                package("app", "bin", dependencies), package("lib", "lib", json!([])),
                package("extra", "lib", json!([])),
            ],
            "resolve": {"nodes": [{"id": "app 0.1.0", "deps": uses.iter().map(|u| json!({"pkg": format!("{u} 0.1.0")})).collect::<Vec<_>>()}]},
        });
        fs::write(self.dir.join("metadata.json"), metadata.to_string()).unwrap();
    }

    /// Returns the command `pravel` with the stand-in as Cargo, run in `app` below the folder.
    fn pravel(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pravel"));
        command.args(args).current_dir(self.dir.join("app"));
        command
            .env("CARGO", self.dir.join("cargo"))
            .env("FAKE_DIR", &self.dir);
        command.env("CARGO_TARGET_DIR", self.dir.join("elsewhere"));
        // The folder comes first, so that a `cargo-tauri` of a test is found and no other one is.
        let path = format!("{}:/usr/bin:/bin", self.dir.display());
        command.env("PATH", path);
        command
    }

    /// Runs `pravel` to its end and returns its exit code and what it printed on standard error.
    fn run(&self, args: &[&str]) -> (i32, String) {
        let output = self.pravel(args).output().unwrap();
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    /// Starts `pravel` and keeps it, with its standard error in a file. It is ended with the fixture.
    fn spawn(&mut self, args: &[&str]) -> usize {
        fs::write(self.dir.join("serve"), "").unwrap();
        let error = File::create(self.dir.join("stderr")).unwrap();
        let child = self
            .pravel(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(error)
            .spawn()
            .unwrap();
        self.children.push(child);
        self.children.len() - 1
    }

    /// Returns what Cargo was asked, one line for each call.
    fn log(&self) -> Vec<String> {
        let text = fs::read_to_string(self.dir.join("log")).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }

    /// Returns what `pravel` printed on standard error since it was started.
    fn stderr(&self) -> String {
        fs::read_to_string(self.dir.join("stderr")).unwrap_or_default()
    }

    /// Waits until the file `name` of the folder exists and has text, and returns it.
    fn wait_for(&self, name: &str) -> String {
        self.wait_until(&format!("the file {name}"), || {
            // A file that exists but is still empty is being written.
            fs::read_to_string(self.dir.join(name))
                .ok()
                .filter(|text| !text.is_empty())
        })
    }

    /// Waits until `look` finds something. Fails the test after a time.
    fn wait_until<T>(&self, what: &str, mut look: impl FnMut() -> Option<T>) -> T {
        let limit = Instant::now() + Duration::from_secs(30);
        while Instant::now() < limit {
            if let Some(found) = look() {
                return found;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("waited too long for {what}; pravel said: {}", self.stderr());
    }

    /// Changes a source file of the application, so that its modification time is later than before.
    fn touch(&self, relative: &str, content: &str) {
        let path = self.dir.join(relative);
        fs::write(&path, content).unwrap();
        let later = SystemTime::now() + Duration::from_secs(60 * u64::from(content.len() as u32));
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(later)
            .unwrap();
    }

    /// Tells whether a process exists.
    fn alive(pid: &str) -> bool {
        let script = r#"kill -s 0 -- "$0" 2>/dev/null"#;
        Command::new("sh")
            .args(["-c", script, pid.trim()])
            .status()
            .unwrap()
            .success()
    }

    /// Waits until a process is gone.
    fn wait_gone(&self, pid: &str) {
        self.wait_until(&format!("the end of process {pid}"), || {
            (!Self::alive(pid)).then_some(())
        });
    }
}

impl Drop for Fixture {
    /// Ends the processes that are left and removes the folder.
    fn drop(&mut self) {
        for child in &mut self.children {
            child.kill().ok();
            child.wait().ok();
        }
        // The guards end the applications of the processes just killed.
        let limit = Instant::now() + Duration::from_secs(10);
        while Instant::now() < limit {
            let pid =
                (1..=9).filter_map(|n| fs::read_to_string(self.dir.join(format!("pid-{n}"))).ok());
            if pid.into_iter().all(|pid| !Self::alive(&pid)) {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        fs::remove_dir_all(&self.dir).ok();
    }
}

/// CR-a: the arguments each command gives to Cargo, from the folder of a package and with a package named.
#[test]
fn cr4_d_the_arguments_reach_cargo() {
    let fixture = Fixture::new("arguments");
    let cases: [(&[&str], &str); 7] = [
        (
            &["start", "--release", "-F", "x", "--", "--port", "1"],
            "run -p app --bin app --release --features x -- --port 1",
        ),
        (
            &["start", "app", "--prod"],
            "run -p app --bin app --release",
        ),
        (&["build", "lib"], "build -p lib"),
        (&["test", "--", "--nocapture"], "test -p app -- --nocapture"),
        (&["test"], "test -p app"),
        (&["lint"], "clippy --workspace --all-targets -- -D warnings"),
        (&["format", "--check"], "fmt --all --check"),
    ];
    for (args, expected) in cases {
        let (code, _) = fixture.run(args);
        assert_eq!(code, 0, "{args:?}");
        assert_eq!(fixture.log().last().unwrap(), expected, "{args:?}");
    }
    // The packages come from `cargo metadata`, which `format` does not need; `lint` reads the workspace (CR10).
    let log = fixture.log();
    assert_eq!(
        log.iter()
            .filter(|line| line.starts_with("metadata"))
            .count(),
        6
    );
    assert_eq!(log[0], "metadata --format-version 1");
}

/// CR10: a block that declares a class that nothing names is an error of `lint`, after the output of Cargo, and a
/// warning of `build` and `start`, which go on.
#[test]
fn cr10_a_an_empty_class_that_nothing_names() {
    let fixture = Fixture::new("empty-class");
    let source = "#[injectable]\nimpl Userz {\n    pub fn all(&self) {}\n}\nfn main() {}\n";
    fs::write(fixture.dir.join("app/src/main.rs"), source).unwrap();
    let (code, stderr) = fixture.run(&["lint"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.starts_with("error: nothing names the class `Userz`, which this block declares."),
        "{stderr}"
    );
    assert!(stderr.contains("  --> app/src/main.rs:2:6\n"), "{stderr}");
    assert!(
        stderr
            .ends_with("error: could not lint the workspace: nothing names the class of 1 block\n"),
        "{stderr}"
    );
    assert_eq!(
        fixture.log().last().unwrap(),
        "clippy --workspace --all-targets -- -D warnings"
    );
    let (code, stderr) = fixture.run(&["build"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stderr.starts_with("warning: nothing names the class `Userz`"),
        "{stderr}"
    );
    assert_eq!(fixture.log().last().unwrap(), "build -p app");
    // A name that something uses is silent.
    fs::write(
        fixture.dir.join("app/src/main.rs"),
        source.replace("fn main() {}", "fn main() { Userz; }"),
    )
    .unwrap();
    let (code, stderr) = fixture.run(&["lint"]);
    assert_eq!((code, stderr.as_str()), (0, ""));
}

/// FL-10, FL-11: folders that use each other are a warning of `lint`, after the output of Cargo, which keeps the exit
/// code of Cargo; with an empty class it is 1. Without a finding nothing is written and Cargo gets the same arguments.
#[test]
fn fl10_fl11_folders_that_use_each_other() {
    let fixture = Fixture::new("folder-loops");
    let write = |path: &str, text: &str| {
        let file = fixture.dir.join("app/src").join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    };
    write("main.rs", "mod jobs;\nmod profiles;\nfn main() {}\n");
    for (name, other) in [("jobs", "profiles"), ("profiles", "jobs")] {
        write(
            &format!("{name}/mod.rs"),
            &format!("mod {name}_module;\nuse crate::{other}::X;\n"),
        );
        write(&format!("{name}/{name}_module.rs"), "");
    }
    let program = fixture.dir.join("cargo");
    let noisy = STAND_IN.replace("*) exit", "*) echo from-cargo >&2; exit");
    fs::write(&program, noisy).unwrap();
    let expected = "from-cargo\nwarning: the folders `jobs` and `profiles` use each other. Move what both need into a folder of its own, or allow it with `allowed-loops = [[\"jobs\", \"profiles\"]]` in `[package.metadata.pravel]`\n  --> app/src/jobs/mod.rs:2:12\n  --> app/src/profiles/mod.rs:2:12\n";
    let lint = "clippy --workspace --all-targets -- -D warnings";
    for code in [0, 101] {
        fs::write(fixture.dir.join("code"), code.to_string()).unwrap();
        assert_eq!(fixture.run(&["lint"]), (code, expected.to_owned()));
        assert_eq!(fixture.log().last().unwrap(), lint);
    }
    // FL-12: the other commands do not look for loops.
    fs::write(fixture.dir.join("code"), "0").unwrap();
    assert_eq!(fixture.run(&["build"]), (0, String::new()));

    write(
        "profiles/profiles_module.rs",
        "#[injectable]\nimpl Userz {\n    pub fn all(&self) {}\n}\n",
    );
    let text = fs::read_to_string(fixture.dir.join("metadata.json")).unwrap();
    let mut metadata: serde_json::Value = serde_json::from_str(&text).unwrap();
    metadata["packages"][0]["metadata"] = json!({"pravel": {"allowed-loops": "jobs"}});
    fs::write(fixture.dir.join("metadata.json"), metadata.to_string()).unwrap();
    let (code, stderr) = fixture.run(&["lint"]);
    assert_eq!(code, 1, "{stderr}");
    let order = [
        "from-cargo\n",
        "warning: `allowed-loops` in `[package.metadata.pravel]` of `app` is not",
        "warning: the folders `jobs` and `profiles`",
        "error: nothing names the class `Userz`",
        "error: could not lint the workspace",
    ];
    let places: Vec<usize> = order
        .iter()
        .map(|part| stderr.find(part).unwrap())
        .collect();
    assert!(places.is_sorted(), "{stderr}");

    write("profiles/profiles_module.rs", "");
    metadata["packages"][0]["metadata"] =
        json!({"pravel": {"allowed-loops": [["profiles", "jobs"]]}});
    fs::write(fixture.dir.join("metadata.json"), metadata.to_string()).unwrap();
    assert_eq!(fixture.run(&["lint"]), (0, "from-cargo\n".to_owned()));
    assert_eq!(fixture.log().last().unwrap(), lint);
}

/// CR-b: the exit code is Cargo's, and `CARGO_TARGET_DIR` and the folder reach it unchanged.
#[test]
fn cr5_a_the_environment_and_the_exit_code() {
    let fixture = Fixture::new("exit");
    fs::write(fixture.dir.join("code"), "101").unwrap();
    assert_eq!(fixture.run(&["test"]).0, 101);
    assert_eq!(fixture.run(&["lint"]).0, 101);
    let where_ = fs::read_to_string(fixture.dir.join("where")).unwrap();
    let last = where_.lines().last().unwrap();
    assert!(
        last.ends_with(&format!("{}/elsewhere", fixture.dir.display())),
        "{last}"
    );
    // The shell prints the real path, and the temporary folder of macOS is behind a link.
    let app = fixture.dir.join("app").canonicalize().unwrap();
    assert!(last.starts_with(app.to_str().unwrap()), "{last}");
}

/// CR-c: from a folder of no package the error lists the choices, and a package that does not exist is refused.
#[test]
fn cr2_c_the_choices_are_listed() {
    let fixture = Fixture::new("choices");
    let output = fixture
        .pravel(&["build"])
        .current_dir(&fixture.dir)
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        stderr,
        "error: this folder is in no package. Name one: app, extra, lib\n"
    );
    let (code, stderr) = fixture.run(&["start", "lib"]);
    assert_eq!(
        (code, stderr.as_str()),
        (1, "error: `lib` has no binary to start\n")
    );
    let (code, stderr) = fixture.run(&["start", "x"]);
    assert_eq!(code, 1);
    assert!(stderr.ends_with("Choose one of: app\n"), "{stderr}");
    let (code, stderr) = fixture.run(&["start", "--bogus"]);
    assert_eq!(code, 2);
    assert!(
        stderr.starts_with("error: unknown option `--bogus` for `pravel start`"),
        "{stderr}"
    );
    assert!(stderr.contains("Usage: pravel start"), "{stderr}");
}

/// CR-d: without Cargo the message says so and the exit code is 1.
#[test]
fn cr1_a_cargo_is_missing() {
    let fixture = Fixture::new("missing");
    let mut command = fixture.pravel(&["lint"]);
    let output = command
        .env("CARGO", fixture.dir.join("nowhere"))
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr.starts_with("error: ")
            && stderr.contains("was not found. Install Rust from https://rustup.rs"),
        "{stderr}"
    );
}

/// CR-e: the application starts after a good build, restarts after a change in its sources or in a package it depends
/// on, is told to stop with SIGTERM first, and the old one is gone before the new one runs; a file the application
/// writes does not restart it.
#[test]
fn cr7_a_a_change_restarts_the_application() {
    let mut fixture = Fixture::new("restart");
    fixture.spawn(&["start", "--watch"]);
    let first = fixture.wait_for("pid-1");
    assert_eq!(
        fixture.log()[1..],
        ["build -p app --bin app", "run -p app --bin app"]
    );
    fixture.touch("app/data.db", "not watched");
    fixture.touch("lib/src/lib.rs", "pub fn changed() {}\n");
    let second = fixture.wait_for("pid-2");
    assert_eq!(fixture.wait_for("term-1"), "bye\n");
    assert!(!Fixture::alive(&first));
    assert!(Fixture::alive(&second));
    assert!(!fixture.dir.join("pid-3").exists());
    assert!(fixture.stderr().contains("changed"), "{}", fixture.stderr());
}

/// CR-e: a failed build leaves the running application alone and says so; the next change builds again.
#[test]
fn cr7_b_a_failed_build_keeps_the_application() {
    let mut fixture = Fixture::new("failed");
    fixture.spawn(&["start", "--watch"]);
    let first = fixture.wait_for("pid-1");
    fs::write(fixture.dir.join("build-exit"), "1").unwrap();
    fixture.touch("app/src/main.rs", "fn main() { broken }\n");
    fixture.wait_until("the notice", || {
        fixture
            .stderr()
            .contains("the build failed; the application keeps running")
            .then_some(())
    });
    assert!(Fixture::alive(&first));
    assert!(!fixture.dir.join("pid-2").exists());
    fs::write(fixture.dir.join("build-exit"), "0").unwrap();
    fixture.touch("app/src/main.rs", "fn main() { fixed(); }\n");
    let second = fixture.wait_for("pid-2");
    fixture.wait_gone(&first);
    assert!(Fixture::alive(&second));
}

/// CR-e: an application that ended waits for the next change, and `build --watch` builds again after a change.
#[test]
fn cr7_c_build_and_ended_applications() {
    let mut fixture = Fixture::new("build");
    fixture.spawn(&["build", "--watch"]);
    fixture.wait_until("the first build", || {
        fixture.stderr().contains("build succeeded").then_some(())
    });
    fixture.touch("app/src/main.rs", "fn main() { again(); }\n");
    fixture.wait_until("the second build", || {
        (fixture
            .log()
            .iter()
            .filter(|l| *l == "build -p app")
            .count()
            == 2)
            .then_some(())
    });
}

/// CR-f: when `pravel` is killed without a chance to clean up, the guard ends the application and what it started.
#[test]
fn cr8_d_nothing_is_left_when_the_cli_is_killed() {
    let mut fixture = Fixture::new("killed");
    let at = fixture.spawn(&["start", "--watch"]);
    let pid = fixture.wait_for("pid-1");
    fixture.children[at].kill().unwrap();
    fixture.children[at].wait().unwrap();
    fixture.wait_gone(&pid);
    assert_eq!(fixture.wait_for("term-1"), "bye\n");
}

/// CA2: `add` gives Cargo the source of `pravel`, and `remove` passes its names on.
#[test]
fn ca2_e_add_and_remove_reach_cargo() {
    let fixture = Fixture::new("add");
    let repository = fixture.dir.join("repository");
    for folder in ["crates/pravel", "extensions/websockets"] {
        fs::create_dir_all(repository.join(folder)).unwrap();
        fs::write(repository.join(folder).join("Cargo.toml"), "").unwrap();
    }
    fixture.metadata(json!([{"name": "pravel", "path": repository.join("crates/pravel")}]));
    // With several packages each feature names its package; nothing runs when one does not (rule CA1).
    let (code, stderr) = fixture.run(&[
        "add",
        "pravel-websockets",
        "serde@1",
        "--features",
        "derive",
    ]);
    assert_eq!(code, 1, "{stderr}");
    assert!(
        stderr.contains("name the package of each feature, as in `serde/derive`"),
        "{stderr}"
    );
    assert!(!fixture.log().iter().any(|line| line.starts_with("add")));
    let features = "serde/derive,pravel-websockets/tls";
    let (code, stderr) = fixture.run(&["add", "pravel-websockets", "serde@1", "-F", features]);
    assert_eq!(code, 0, "{stderr}");
    let log = fixture.log();
    let websockets = repository.join("extensions/websockets");
    // The metadata is read without the dependency graph: the folder of `pravel` is known without it.
    assert_eq!(log[0], "metadata --format-version 1 --no-deps");
    assert_eq!(log[1], "metadata --format-version 1 --no-deps");
    assert_eq!(log[2], "add -p app serde@1 --features derive");
    assert_eq!(
        log[3],
        format!("add -p app --features tls --path {}", websockets.display())
    );
    assert_eq!(fixture.run(&["remove", "serde", "--dev"]).0, 0);
    let log = fixture.log();
    assert_eq!(log[log.len() - 2], "metadata --format-version 1 --no-deps");
    assert_eq!(log[log.len() - 1], "remove -p app serde --dev");
    let _: &Path = &repository;
}

/// CR-a: every command has a help, which exits with 0 and needs no project and no Cargo.
#[test]
fn cr4_e_every_command_has_a_help() {
    let fixture = Fixture::new("help");
    for command in [
        "start", "build", "test", "lint", "format", "check", "info", "add", "remove", "update",
    ] {
        let output = fixture
            .pravel(&[command, "--help"])
            .env("CARGO", "/nowhere")
            .output()
            .unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert_eq!(output.status.code(), Some(0), "{command}");
        assert!(
            stdout.starts_with(&format!("Usage: pravel {command}")),
            "{stdout}"
        );
        assert!(stdout.contains("-h, --help"), "{stdout}");
    }
    assert!(!fixture.dir.join("log").exists());
}

/// Sends a signal to a process the fixture started.
fn signal(child: &Child, name: &str) {
    let status = Command::new("kill")
        .args(["-s", name, &child.id().to_string()])
        .status()
        .unwrap();
    assert!(status.success());
}

impl Fixture {
    /// Waits until the process number `at` ends, and returns its exit code, or `None` for a signal.
    fn wait_exit(&mut self, at: usize) -> Option<i32> {
        let limit = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(status) = self.children[at].try_wait().unwrap() {
                return status.code();
            }
            assert!(Instant::now() < limit, "pravel did not end");
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// Counts the calls of Cargo for `word`.
    fn calls(&self, word: &str) -> usize {
        let text = fs::read_to_string(self.dir.join("calls")).unwrap_or_default();
        text.lines()
            .filter(|line| line.split(' ').next() == Some(word))
            .count()
    }
}

/// CR8: the application of `start --watch` has no standard input, so that it is not stopped in the background of a
/// terminal when it reads it.
#[test]
fn cr8_e_the_application_has_no_standard_input() {
    let mut fixture = Fixture::new("stdin");
    fixture.spawn(&["start", "--watch"]);
    assert_eq!(fixture.wait_for("stdin-1"), "eof\n");
}

/// CR8: SIGTERM and SIGINT make the CLI stop the application, wait until it is gone and exit with the code of the
/// signal; the application's shutdown takes a second, and the CLI is still there while it runs.
#[test]
fn cr8_f_signals_end_the_application_before_the_cli() {
    for (name, expected) in [("TERM", 143), ("INT", 130)] {
        let mut fixture = Fixture::new(&format!("signal-{name}"));
        fs::write(fixture.dir.join("slow"), "1").unwrap();
        let at = fixture.spawn(&["start", "--watch"]);
        let pid = fixture.wait_for("pid-1");
        signal(&fixture.children[at], name);
        assert_eq!(fixture.wait_exit(at), Some(expected), "{name}");
        // The CLI ended after the application did: the note of its shutdown is there, and the process is gone.
        assert_eq!(fixture.wait_for("term-1"), "bye\n");
        assert!(!Fixture::alive(&pid), "{name}");
    }
}

/// CR8: Cargo itself runs under a guard in watch mode: when the CLI is killed, a build in progress ends; when it gets
/// SIGTERM, the build is stopped and the CLI ends.
#[test]
fn cr8_g_a_build_in_progress_does_not_outlive_the_cli() {
    let mut fixture = Fixture::new("hung");
    fs::write(fixture.dir.join("hang"), "").unwrap();
    let at = fixture.spawn(&["build", "--watch"]);
    let pid = fixture.wait_for("hung-pid");
    fixture.children[at].kill().unwrap();
    fixture.children[at].wait().unwrap();
    fixture.wait_gone(&pid);

    let mut fixture = Fixture::new("hung-term");
    fs::write(fixture.dir.join("hang"), "").unwrap();
    let at = fixture.spawn(&["test", "--watch"]);
    let pid = fixture.wait_for("hung-pid");
    signal(&fixture.children[at], "TERM");
    assert_eq!(fixture.wait_exit(at), Some(143));
    assert!(!Fixture::alive(&pid));
}

/// CR6: the packages are read again when a manifest changes, so that a dependency added by a path is watched from then
/// on; when they cannot be read, the old list stays.
#[test]
fn cr6_h_a_manifest_change_reads_the_packages_again() {
    let mut fixture = Fixture::new("reload");
    fixture.spawn(&["build", "--watch"]);
    fixture.wait_until("the first build", || {
        (fixture.calls("build") == 1).then_some(())
    });
    fixture.touch("extra/src/lib.rs", "pub fn a() {}\n");
    fixture.metadata_of(json!([]), &["lib", "extra"]);
    fixture.touch("app/Cargo.toml", "[package]\n");
    fixture.wait_until("the build after the manifest", || {
        (fixture.calls("build") == 2).then_some(())
    });
    fixture.touch("extra/src/lib.rs", "pub fn b() {}\n");
    fixture.wait_until("the build after the new dependency", || {
        (fixture.calls("build") == 3).then_some(())
    });
    fs::write(fixture.dir.join("metadata.json"), "not json").unwrap();
    fixture.touch("app/Cargo.toml", "[package]\nname = \"app\"\n");
    fixture.wait_until("the build with the old list", || {
        (fixture.calls("build") == 4).then_some(())
    });
    assert!(
        fixture.stderr().contains("could not be read again"),
        "{}",
        fixture.stderr()
    );
    fixture.touch("extra/src/lib.rs", "pub fn c() {}\n");
    fixture.wait_until("the build with the old list again", || {
        (fixture.calls("build") == 5).then_some(())
    });
}

/// CR6: a build that writes a file below `src` again with the content it had, and the lock file it writes, do not
/// start another build; one change of the manifest builds once.
#[test]
fn cr6_i_what_the_build_writes_is_no_change() {
    let mut fixture = Fixture::new("own-writes");
    fs::write(fixture.dir.join("app/src/gen.rs"), "same\n").unwrap();
    fs::write(
        fixture.dir.join("on-build"),
        "echo same > \"$D/app/src/gen.rs\"\n[ -f \"$D/lock\" ] && { rm \"$D/lock\"; echo l >> \"$D/Cargo.lock\"; }\n",
    )
    .unwrap();
    fixture.spawn(&["start", "--watch"]);
    fixture.wait_for("pid-1");
    fs::write(fixture.dir.join("lock"), "").unwrap();
    fixture.touch("app/Cargo.toml", "[package]\n");
    fixture.wait_until("the second run", || {
        fixture.dir.join("pid-2").exists().then_some(())
    });
    // Time for a wrong third build to show.
    thread::sleep(Duration::from_secs(3));
    assert_eq!(fixture.calls("build"), 2);
    assert!(!fixture.dir.join("pid-3").exists());
}

/// The `tauri.conf.json` of an application whose page is the folder `ui`.
const CONFIG: &str = r#"{"build": {"frontendDist": "ui"}}"#;

impl Fixture {
    /// Makes `app` an application with a window, with `config` as its `tauri.conf.json`.
    fn window(&self, config: &str) {
        self.metadata(json!([
            {"name": "lib", "path": self.dir.join("lib")},
            {"name": "pravel-app"},
        ]));
        fs::create_dir_all(self.dir.join("app/ui")).unwrap();
        fs::write(self.dir.join("app/ui/index.html"), "<p>1</p>").unwrap();
        fs::write(self.dir.join("app/tauri.conf.json"), config).unwrap();
    }

    /// Puts a stand-in for the tool of Tauri on `PATH`, which says it has the version `version`.
    fn tool(&self, version: &str) {
        let script =
            format!("#!/bin/sh\n[ \"$2\" = --version ] && echo 'tauri-cli {version}'\nexit 0\n");
        let program = self.dir.join("cargo-tauri");
        fs::write(&program, script).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Runs `pravel` to its end and returns its exit code, standard output and standard error.
    fn output(&self, args: &[&str]) -> (i32, String, String) {
        let output = self.pravel(args).output().unwrap();
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }
}

/// AP-C1, C2: an application starts with `cargo run`, with or without a configuration, and needs no other tool;
/// with `build.devUrl` it starts with `cargo tauri dev` in the folder of the package.
#[test]
fn ap_c2_start_of_an_application() {
    let fixture = Fixture::new("app-start");
    fixture.window(CONFIG);
    assert_eq!(fixture.run(&["start"]).0, 0);
    assert_eq!(fixture.log().last().unwrap(), "run -p app --bin app");
    fs::remove_file(fixture.dir.join("app/tauri.conf.json")).unwrap();
    assert_eq!(fixture.run(&["start"]).0, 0);
    assert_eq!(fixture.log().last().unwrap(), "run -p app --bin app");

    fixture.window(r#"{"build": {"devUrl": "http://localhost:1420"}}"#);
    fixture.tool("2.13.1");
    let (code, stderr) = fixture.run(&["start", "--release", "--", "--port", "1"]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(
        fixture.log().last().unwrap(),
        "tauri dev --release -- -- --port 1"
    );
}

/// AP-C4, C5: `build desktop` runs the tool of Tauri in the folder of the package, passes on what follows `--` and
/// says where the installers are; `build` without a target stays `cargo build`.
#[test]
fn ap_c4_build_desktop() {
    let fixture = Fixture::new("app-build");
    fixture.window(CONFIG);
    fixture.tool("2.13.1");
    let (code, stdout, stderr) = fixture.output(&["build", "desktop", "-F", "x", "--", "--debug"]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(
        fixture.log().last().unwrap(),
        "tauri build --features x --debug"
    );
    let folder = fixture.dir.join("target/debug/bundle");
    assert_eq!(
        stdout,
        format!("pravel: the installers are in {}\n", folder.display())
    );
    let ran = fs::read_to_string(fixture.dir.join("where")).unwrap();
    let app = fixture.dir.join("app").canonicalize().unwrap();
    assert!(
        ran.lines()
            .last()
            .unwrap()
            .starts_with(app.to_str().unwrap()),
        "{ran}"
    );
    let (code, stderr) = fixture.run(&["build", "desktop", "app"]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(fixture.log().last().unwrap(), "tauri build");
    assert_eq!(fixture.run(&["build"]).0, 0);
    assert_eq!(fixture.log().last().unwrap(), "build -p app");
    let (code, stderr) = fixture.run(&["build", "desktop", "--watch"]);
    assert_eq!(
        (code, stderr.as_str()),
        (1, "error: `pravel build desktop` does not take `--watch`\n")
    );
}

/// AP-C1, C4, C6: without `tauri.conf.json` there is nothing to build; a package named `desktop` wins over the
/// target; `mobile` is not there yet.
#[test]
fn ap_c4_targets_and_packages() {
    let fixture = Fixture::new("app-targets");
    let (code, stderr) = fixture.run(&["build", "desktop"]);
    assert_eq!(
        (code, stderr.as_str()),
        (
            1,
            "error: no `tauri.conf.json` in app: run `pravel add app`\n"
        )
    );
    let (code, stderr) = fixture.run(&["build", "mobile"]);
    assert_eq!(
        (code, stderr.as_str()),
        (1, "error: the target `mobile` is not available yet\n")
    );
    let metadata = fs::read_to_string(fixture.dir.join("metadata.json")).unwrap();
    fs::write(
        fixture.dir.join("metadata.json"),
        metadata.replace("extra", "desktop"),
    )
    .unwrap();
    assert_eq!(fixture.run(&["build", "desktop"]).0, 0);
    assert_eq!(fixture.log().last().unwrap(), "build -p desktop");
    let (code, stderr) = fixture.run(&["build", "desktop", "app"]);
    assert_eq!(
        (code, stderr.as_str()),
        (1, "error: unexpected argument `app`\n")
    );
}

/// AP-C7: a missing tool of Tauri, or one that is not version 2, is told with the line that installs it, and nothing
/// is built.
#[test]
fn ap_c7_the_tool_of_tauri() {
    let fixture = Fixture::new("app-tool");
    fixture.window(r#"{"build": {"devUrl": "http://localhost:1420"}}"#);
    let expected = "error: this needs the tool of Tauri 2: cargo install tauri-cli --version \"^2\" --locked\n";
    for version in [None, Some("1.6.0")] {
        if let Some(version) = version {
            fixture.tool(version);
        }
        for args in [&["build", "desktop"][..], &["start"]] {
            let (code, stderr) = fixture.run(args);
            assert_eq!(
                (code, stderr.as_str()),
                (1, expected),
                "{version:?} {args:?}"
            );
        }
    }
    assert!(!fixture.log().iter().any(|line| line == "tauri build"));
}

/// AP-C3: a change of the page, of the configuration or of a capability restarts an application.
#[test]
fn ap_c3_the_page_is_watched() {
    let mut fixture = Fixture::new("app-watch");
    fixture.window(CONFIG);
    fixture.spawn(&["start", "--watch"]);
    fixture.wait_for("pid-1");
    fixture.touch("app/ui/index.html", "<p>second</p>");
    fixture.wait_for("pid-2");
    fixture.touch(
        "app/tauri.conf.json",
        r#"{"build": {"frontendDist": "page"}}"#,
    );
    fixture.wait_for("pid-3");
    fs::create_dir_all(fixture.dir.join("app/capabilities")).unwrap();
    fixture.touch("app/capabilities/default.json", "{}");
    fixture.wait_for("pid-4");
}

/// AP 6.1: the dependency names the version or the repository `pravel` comes from.
#[test]
fn ap_add_names_the_source_of_pravel() {
    let cases = [
        (
            "registry",
            json!([{"name": "pravel"}]),
            "pravel-app = { version = \"=0.6.0\", default-features = false }",
        ),
        (
            "git",
            json!([{"name": "pravel", "source": "git+https://github.com/praveldev/pravel?branch=next"}]),
            "pravel-app = { git = \"https://github.com/praveldev/app\", default-features = false }",
        ),
    ];
    for (label, dependencies, expected) in cases {
        let fixture = Fixture::new(&format!("app-{label}"));
        fixture.metadata(dependencies);
        let text = fs::read_to_string(fixture.dir.join("metadata.json")).unwrap();
        let mut metadata: serde_json::Value = serde_json::from_str(&text).unwrap();
        metadata["packages"].as_array_mut().unwrap().push(json!({
            "name": "pravel", "version": "0.6.0", "source": "registry+x",
        }));
        fs::write(fixture.dir.join("metadata.json"), metadata.to_string()).unwrap();
        fs::write(
            fixture.dir.join("app/Cargo.toml"),
            "[package]\nname = \"app\"\n",
        )
        .unwrap();
        let (code, stderr) = fixture.run(&["add", "app"]);
        assert_eq!(code, 0, "{stderr}");
        let manifest = fs::read_to_string(fixture.dir.join("app/Cargo.toml")).unwrap();
        assert!(manifest.contains(expected), "{manifest}");
    }
}

/// AP-C5: a release build of an application with `build.devUrl` warns that the program would load the page from there.
#[test]
fn ap_c5_release_with_a_dev_url() {
    let fixture = Fixture::new("app-release");
    fixture.window(r#"{"build": {"devUrl": "http://localhost:1420"}}"#);
    let (code, stderr) = fixture.run(&["build", "--release"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stderr.starts_with("warning: `build.devUrl` is set")
            && stderr.contains("pravel build desktop"),
        "{stderr}"
    );
    assert_eq!(fixture.log().last().unwrap(), "build -p app --release");
    assert_eq!(fixture.run(&["build"]), (0, String::new()));
    fixture.window(CONFIG);
    assert_eq!(fixture.run(&["build", "--release"]), (0, String::new()));
}
