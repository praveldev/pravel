//! The Cargo program: how it is found, started and replaced by (rules CR1, CR5).

use std::{
    ffi::OsString,
    io,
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
        let mut command = self.command(&args, dir);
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
