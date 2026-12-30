//! The Cargo program: how it is found, started and replaced by (rules CR1, CR5).

use std::{
    ffi::OsString,
    io::{self, Write},
    path::Path,
    process::{Command, Stdio},
};

/// The program that does the work: `$CARGO`, else `cargo`.
#[derive(Debug, Clone)]
pub struct Cargo {
    /// The name or path of the program.
    program: OsString,
}

impl Cargo {
    /// Takes the program from the environment variable `CARGO`, or `cargo` from `PATH` when it is empty or missing.
    pub fn from_env() -> Self {
        let program = std::env::var_os("CARGO").filter(|program| !program.is_empty());
        Self::new(program.unwrap_or_else(|| "cargo".into()))
    }

    /// Uses `program`.
    pub fn new(program: impl Into<OsString>) -> Self {
        Self {
            program: program.into(),
        }
    }

    /// Creates a command for `cargo` with these arguments, run in `dir`. The environment is passed on unchanged.
    pub fn command(&self, args: &[String], dir: &Path) -> Command {
        let mut command = Command::new(&self.program);
        command.args(args).current_dir(dir);
        command
    }

    /// Says why `error` stopped Cargo from starting, for the user.
    pub fn unavailable(&self, error: &io::Error) -> String {
        match error.kind() {
            io::ErrorKind::NotFound => format!(
                "{} was not found. Install Rust from https://rustup.rs, or set CARGO to the program",
                self.program.to_string_lossy()
            ),
            _ => format!("cannot start {}: {error}", self.program.to_string_lossy()),
        }
    }

    /// Runs `cargo metadata` in `dir` and returns what it printed. Without `graph` it asks for the packages of the
    /// workspace only (`--no-deps`), which works while the dependencies cannot be resolved. Fails with a message when
    /// Cargo cannot start or finds no project.
    pub fn metadata(&self, dir: &Path, graph: bool) -> Result<String, String> {
        let mut args = vec!["metadata".to_owned(), "--format-version".into(), "1".into()];
        if !graph {
            args.push("--no-deps".to_owned());
        }
        self.read_metadata(&args, dir)
    }

    /// Runs `cargo metadata` with the graph and `--offline`. Fails when a dependency is not on this machine. Crates of
    /// other platforms are never downloaded by a build, so when the full graph fails it asks for this platform only
    /// (`--filter-platform`).
    pub fn metadata_offline(&self, dir: &Path) -> Result<String, String> {
        let words = ["metadata", "--format-version", "1", "--offline"];
        let mut args: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
        let error = match self.read_metadata(&args, dir) {
            Ok(json) => return Ok(json),
            Err(error) => error,
        };
        let Some(host) = self.host(dir) else {
            return Err(error);
        };
        args.extend(["--filter-platform".to_owned(), host]);
        self.read_metadata(&args, dir)
    }

    /// Returns the platform that Cargo builds for, from the `host:` line of `cargo -vV`.
    fn host(&self, dir: &Path) -> Option<String> {
        let mut command = self.command(&["-vV".to_owned()], dir);
        let output = command.stdin(Stdio::null()).output().ok()?;
        let text = String::from_utf8(output.stdout).ok()?;
        let host = text.lines().find_map(|line| line.strip_prefix("host: "))?;
        Some(host.trim().to_owned())
    }

    /// Runs a call of `cargo metadata` and returns what it printed.
    fn read_metadata(&self, args: &[String], dir: &Path) -> Result<String, String> {
        let mut command = self.command(args, dir);
        let output = command
            .stdin(Stdio::null())
            .output()
            .map_err(|error| self.unavailable(&error))?;
        if output.status.success() {
            return String::from_utf8(output.stdout)
                .map_err(|_| "`cargo metadata` did not print UTF-8".to_owned());
        }
        let message = String::from_utf8_lossy(&output.stderr);
        match message.contains("could not find `Cargo.toml`") {
            true => Err("no `Cargo.toml` in this folder or above".to_owned()),
            false => Err(message.trim().trim_start_matches("error: ").to_owned()),
        }
    }

    /// Runs `cargo` with these arguments, with the output of this process, and returns its exit code (127 for a
    /// process that a signal ended). Fails with a message when Cargo cannot start.
    pub fn run(&self, args: &[String], dir: &Path) -> Result<u8, String> {
        let status = self
            .command(args, dir)
            .status()
            .map_err(|error| self.unavailable(&error))?;
        Ok(exit_code(status.code()))
    }

    /// Runs `cargo` with `input` as the standard input of the program that it starts. Returns the exit code and, with
    /// `capture`, the standard output. Fails with a message when Cargo cannot start.
    pub fn run_with_input(
        &self,
        args: &[String],
        dir: &Path,
        input: &str,
        capture: bool,
    ) -> Result<(u8, String), String> {
        let mut command = self.command(args, dir);
        command.stdin(Stdio::piped());
        if capture {
            command.stdout(Stdio::piped());
        }
        let mut child = command.spawn().map_err(|error| self.unavailable(&error))?;
        let pipe = child.stdin.take();
        // Written beside the wait: the program may print much before it reads, or end without reading.
        let output = std::thread::scope(|scope| {
            if let Some(mut pipe) = pipe {
                scope.spawn(move || pipe.write_all(input.as_bytes()).ok());
            }
            child.wait_with_output()
        })
        .map_err(|error| format!("cannot wait for Cargo: {error}"))?;
        let printed = String::from_utf8_lossy(&output.stdout).into_owned();
        Ok((exit_code(output.status.code()), printed))
    }

    /// Replaces this process by `cargo` with these arguments, so signals, colours and the exit code are Cargo's own.
    /// Where a process cannot be replaced it runs `cargo` and returns its exit code. Returns only then, or with a
    /// message when Cargo cannot start.
    pub fn replace_by(&self, args: &[String], dir: &Path) -> Result<u8, String> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            Err(self.unavailable(&self.command(args, dir).exec()))
        }
        #[cfg(not(unix))]
        {
            self.run(args, dir)
        }
    }
}

/// Turns the exit code of a process, if it has one, into a code for this process.
pub fn exit_code(code: Option<i32>) -> u8 {
    code.map_or(127, |code| u8::try_from(code & 0xff).unwrap_or(1))
}

/// Returns `source` as `rustfmt` writes it, or `None` when there is no `rustfmt` or it refuses the text.
pub fn rustfmt(source: &str) -> Option<String> {
    let program = std::env::var_os("RUSTFMT").unwrap_or_else(|| "rustfmt".into());
    let mut child = Command::new(program)
        .args(["--edition", "2024", "--emit", "stdout", "--quiet"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // `rustfmt` reads all of it before it prints, so writing first cannot block.
    child.stdin.take()?.write_all(source.as_bytes()).ok()?;
    let output = child.wait_with_output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    (output.status.success() && !text.is_empty()).then_some(text)
}
