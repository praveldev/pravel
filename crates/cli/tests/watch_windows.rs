//! `pravel start --watch` on Windows, where the file of a running program cannot be replaced. It runs the real Cargo on
//! a package without dependencies; `run.rs` has the other rules, with a Cargo of its own on Unix.

#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::panic)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

/// A package in a folder of its own and the CLI that watches it, both gone at the end.
struct Watched {
    /// The folder of the package.
    dir: PathBuf,
    /// The CLI.
    cli: Child,
}

impl Watched {
    /// Writes the package, whose program says `one`, and starts to watch it.
    fn start() -> Self {
        let dir = std::env::temp_dir().join(format!("pravel-watch-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(dir.join("src")).unwrap();
        let manifest = "[package]\nname = \"watched\"\nedition = \"2024\"\n\n[workspace]\n";
        fs::write(dir.join("Cargo.toml"), manifest).unwrap();
        write_program(&dir, "\"one\"");
        let cli = Command::new(env!("CARGO_BIN_EXE_pravel"))
            .args(["start", "--watch"])
            .current_dir(&dir)
            .env_remove("CARGO_TARGET_DIR")
            .stdout(Stdio::null())
            .stderr(fs::File::create(dir.join("log")).unwrap())
            .spawn()
            .unwrap();
        Self { dir, cli }
    }

    /// Waits until `file` contains `text`. Fails the test after a minute, with what the CLI wrote.
    fn wait(&self, file: &str, text: &str) {
        let limit = Instant::now() + Duration::from_secs(60);
        while Instant::now() < limit {
            if fs::read_to_string(self.dir.join(file)).is_ok_and(|found| found.contains(text)) {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let log = fs::read_to_string(self.dir.join("log")).unwrap();
        panic!("`{file}` never contained `{text}`:\n{log}");
    }
}

impl Drop for Watched {
    /// Ends the CLI with everything it started, then removes the folder.
    fn drop(&mut self) {
        let id = self.cli.id().to_string();
        let mut kill = Command::new("taskkill");
        kill.args(["/T", "/F", "/PID", &id])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        kill.status().ok();
        self.cli.wait().ok();
        // Windows keeps the files of a process for a moment after its end.
        for _ in 0..50 {
            if fs::remove_dir_all(&self.dir).is_ok() {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Writes a program that saves the value of the expression `word` in the file `said` and then runs until it is stopped.
fn write_program(dir: &Path, word: &str) {
    let source = format!(
        "fn main() {{\n    std::fs::write(\"said\", {word}).unwrap();\n    loop {{ std::thread::park(); }}\n}}\n"
    );
    fs::write(dir.join("src").join("main.rs"), source).unwrap();
}

/// CR7: a change replaces the running program, a broken change leaves it running, and the next good one replaces it.
#[test]
fn cr7_w_a_change_replaces_the_running_program() {
    let watched = Watched::start();
    watched.wait("said", "one");
    write_program(&watched.dir, "\"two\"");
    watched.wait("said", "two");
    write_program(&watched.dir, "missing");
    watched.wait("log", "the build failed; the application keeps running");
    write_program(&watched.dir, "\"three\"");
    watched.wait("said", "three");
}
