//! A running application and how it is stopped (rules CR8, CR9).

use std::{
    io,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

/// How long an application may take to end after SIGTERM before it is killed.
pub const GRACE: Duration = Duration::from_secs(5);

/// How often the end of a process is looked for while waiting for it.
const LOOK: Duration = Duration::from_millis(20);

/// What the guard does when the pipe closes: ask the group to end (and to go on, if the terminal stopped it), wait for
/// it up to `$2` seconds, then kill what is left. `$1` is the group.
#[cfg(unix)]
const GUARD: &str = r#"read _
kill -s TERM -- "-$1" 2>/dev/null
kill -s CONT -- "-$1" 2>/dev/null
i=0
while [ "$i" -lt "$2" ] && kill -s 0 -- "-$1" 2>/dev/null; do sleep 1; i=$((i+1)); done
kill -s KILL -- "-$1" 2>/dev/null
true"#;

/// A process started by the CLI, alone in its process group, with a guard that ends it when the CLI ends.
#[derive(Debug)]
pub struct Running {
    /// The process.
    child: Child,
    /// The guard, and the pipe that keeps it waiting. Closing the pipe, or the end of this process, wakes it.
    #[cfg(unix)]
    guard: Option<(Child, std::process::ChildStdin)>,
    /// Whether the process was seen to end.
    ended: Option<ExitStatus>,
}

/// Sends the signal `name` to the process group `group`, without `unsafe`, through the shell. Errors mean the group is
/// gone and are ignored.
#[cfg(unix)]
fn signal_group(name: &str, group: u32) {
    let script = r#"kill -s "$0" -- "-$1" 2>/dev/null"#;
    let mut command = Command::new("sh");
    command.args(["-c", script, name, &group.to_string()]);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.status().ok();
}

/// Starts the guard of `child`, which must be the leader of its group.
#[cfg(unix)]
fn guard_of(child: &Child, shell: &str) -> io::Result<(Child, std::process::ChildStdin)> {
    use std::os::unix::process::CommandExt;
    let group = child.id().to_string();
    let grace = GRACE.as_secs().to_string();
    let mut guard = Command::new(shell);
    guard.args(["-c", GUARD, "pravel-guard", &group, &grace]);
    guard
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    guard.process_group(0);
    let mut guard = guard.spawn().map_err(|error| {
        io::Error::other(format!("the guard (`{shell}`) cannot start: {error}"))
    })?;
    match guard.stdin.take() {
        Some(pipe) => Ok((guard, pipe)),
        None => {
            guard.kill().ok();
            guard.wait().ok();
            Err(io::Error::other("the guard has no pipe"))
        }
    }
}

impl Running {
    /// Starts `command` in a process group of its own, with a guard, and with no standard input: a process in the
    /// background of the terminal that read from it would be stopped (rule CR8). Fails when the process cannot start,
    /// or the guard cannot; the process is then ended and reaped before the error is returned.
    pub fn start(command: Command) -> io::Result<Self> {
        Self::start_with(command, "sh")
    }

    /// Starts `command` as `start` does, with the guard run by the shell `shell`. There is no guard outside Unix.
    #[cfg_attr(not(unix), allow(unused_variables))]
    fn start_with(mut command: Command, shell: &str) -> io::Result<Self> {
        command.stdin(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
            let mut child = command.spawn()?;
            match guard_of(&child, shell) {
                Ok(guard) => Ok(Self {
                    child,
                    guard: Some(guard),
                    ended: None,
                }),
                Err(error) => {
                    // The shell may be what is missing, so the process is killed without it first.
                    child.kill().ok();
                    child.wait().ok();
                    signal_group("KILL", child.id());
                    Err(error)
                }
            }
        }
        #[cfg(not(unix))]
        {
            Ok(Self {
                child: command.spawn()?,
                ended: None,
            })
        }
    }

    /// Returns how the process ended, or `None` while it runs.
    pub fn status(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.ended.is_none() {
            self.ended = self.child.try_wait()?;
            if self.ended.is_some() {
                self.end_group();
            }
        }
        Ok(self.ended)
    }

    /// Kills what is left of the group of a process that ended, and stops the guard.
    fn end_group(&mut self) {
        #[cfg(unix)]
        {
            signal_group("KILL", self.child.id());
            if let Some((mut guard, pipe)) = self.guard.take() {
                // Killed before the pipe closes, or it would end the group a second time.
                guard.kill().ok();
                guard.wait().ok();
                drop(pipe);
            }
        }
    }

    /// Stops the process: SIGTERM to its group, then, after `grace`, SIGKILL. Where there is no SIGTERM, the process is
    /// killed at once. Returns when the process and its group are gone.
    pub fn stop(&mut self, grace: Duration) {
        self.stop_unless(grace, || false);
    }

    /// Stops the process as `stop` does, but sends SIGKILL at once when `hurry` says so, as a second Ctrl-C does.
    pub fn stop_unless(&mut self, grace: Duration, hurry: impl Fn() -> bool) {
        if self.status().ok().flatten().is_some() {
            return;
        }
        #[cfg(unix)]
        {
            signal_group("TERM", self.child.id());
            // A process the terminal stopped does not see SIGTERM until it goes on.
            signal_group("CONT", self.child.id());
        }
        #[cfg(not(unix))]
        self.child.kill().ok();
        let limit = Instant::now() + grace;
        while Instant::now() < limit && !hurry() {
            if self.status().ok().flatten().is_some() {
                return;
            }
            thread::sleep(LOOK);
        }
        #[cfg(unix)]
        signal_group("KILL", self.child.id());
        self.child.kill().ok();
        self.ended = self.child.wait().ok();
        self.end_group();
    }
}

impl Drop for Running {
    /// Stops the process, so that leaving the program in any way leaves nothing behind.
    fn drop(&mut self) {
        self.stop(GRACE);
    }
}

/// Describes how a process ended, for the user.
pub fn describe(status: ExitStatus) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return format!("was ended by signal {signal}");
        }
    }
    match status.code() {
        Some(code) => format!("exited with code {code}"),
        None => "ended".to_owned(),
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::{fs, path::PathBuf};

    use super::*;

    /// A folder of a test, removed at the end.
    struct Folder(PathBuf);

    impl Folder {
        /// Creates an empty folder named after the test.
        fn new(test: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("pravel-process-{test}-{}", std::process::id()));
            fs::remove_dir_all(&path).ok();
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        /// Starts a shell script that writes its process number to `pid`, in a group of its own.
        fn start(&self, script: &str) -> Running {
            let mut command = Command::new("sh");
            command
                .arg("-c")
                .arg(format!("echo $$ > {}/pid\n{script}", self.0.display()));
            Running::start(command).unwrap()
        }

        /// Waits until the script has written its process number and returns it.
        fn pid(&self) -> u32 {
            self.number("pid")
        }

        /// Waits until a file holds a number and returns it: the file exists a moment before it is written.
        fn number(&self, file: &str) -> u32 {
            let limit = Instant::now() + Duration::from_secs(10);
            while Instant::now() < limit {
                if let Ok(text) = fs::read_to_string(self.0.join(file))
                    && let Ok(pid) = text.trim().parse()
                {
                    return pid;
                }
                thread::sleep(LOOK);
            }
            panic!("the script did not write `{file}`");
        }
    }

    impl Drop for Folder {
        /// Removes the folder.
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    /// Tells whether a process or a group of the number `pid` exists.
    fn alive(pid: u32) -> bool {
        let status = Command::new("sh")
            .args(["-c", "kill -s 0 -- \"$0\" 2>/dev/null", &pid.to_string()])
            .status();
        status.unwrap().success()
    }

    /// Waits up to a few seconds for a process to be gone: init reaps a zombie a moment after its parent is gone.
    fn gone(pid: u32) -> bool {
        let limit = Instant::now() + Duration::from_secs(5);
        while alive(pid) && Instant::now() < limit {
            thread::sleep(LOOK);
        }
        !alive(pid)
    }

    /// CR8: SIGTERM comes first, so the application can end by itself, and nothing is left afterwards.
    #[test]
    fn cr8_a_the_stop_is_gentle() {
        let folder = Folder::new("gentle");
        let trap = format!("trap 'echo bye > {}/term; exit 0' TERM", folder.0.display());
        let mut running = folder.start(&format!("{trap}\nwhile :; do sleep 0.05; done"));
        let pid = folder.pid();
        running.stop(Duration::from_secs(10));
        assert_eq!(fs::read_to_string(folder.0.join("term")).unwrap(), "bye\n");
        assert!(
            running
                .status()
                .unwrap()
                .is_some_and(|status| status.code() == Some(0))
        );
        assert!(gone(pid));
    }

    /// CR8: an application that ignores SIGTERM is killed when the grace is over, and so is what it started.
    #[test]
    fn cr8_b_the_stop_ends_in_a_kill() {
        let folder = Folder::new("hard");
        let script = format!(
            "trap '' TERM\nsleep 300 &\necho $! > {}/child\nwait",
            folder.0.display()
        );
        let mut running = folder.start(&script);
        let pid = folder.pid();
        let child = folder.number("child");
        running.stop(Duration::from_millis(200));
        assert!(gone(pid));
        assert!(gone(child));
        assert!(describe(running.status().unwrap().unwrap()).starts_with("was ended by signal"));
    }

    /// CR8: a process the terminal stopped (SIGSTOP stands for it) still ends when it is asked to, because SIGCONT follows
    /// SIGTERM.
    #[test]
    fn cr8_d_a_stopped_process_is_stopped() {
        let folder = Folder::new("stopped");
        let trap = format!("trap 'echo bye > {}/term; exit 0' TERM", folder.0.display());
        let mut running = folder.start(&format!(
            "{trap}\nkill -s STOP $$\nwhile :; do sleep 0.05; done"
        ));
        let pid = folder.pid();
        let limit = Instant::now() + Duration::from_secs(10);
        let state = || {
            let output = Command::new("ps")
                .args(["-o", "stat=", "-p", &pid.to_string()])
                .output()
                .unwrap();
            String::from_utf8(output.stdout).unwrap()
        };
        while !state().starts_with('T') && Instant::now() < limit {
            thread::sleep(LOOK);
        }
        assert!(
            state().starts_with('T'),
            "the process was not stopped: {}",
            state()
        );
        running.stop(Duration::from_secs(10));
        assert_eq!(fs::read_to_string(folder.0.join("term")).unwrap(), "bye\n");
        assert!(gone(pid));
    }

    /// CR8: when the guard cannot start, the process is ended and reaped before the error comes back.
    #[test]
    fn cr8_e_no_guard_no_application() {
        let marker = format!("pravel-noguard-{}", std::process::id());
        let mut command = Command::new("sh");
        command.args(["-c", "while :; do sleep 0.05; done", &marker]);
        let error = Running::start_with(command, "/nowhere/sh").unwrap_err();
        assert!(
            error
                .to_string()
                .contains("the guard (`/nowhere/sh`) cannot start"),
            "{error}"
        );
        let limit = Instant::now() + Duration::from_secs(5);
        let found = || {
            Command::new("pgrep")
                .args(["-f", &marker])
                .status()
                .unwrap()
                .success()
        };
        while found() && Instant::now() < limit {
            thread::sleep(LOOK);
        }
        assert!(!found());
    }

    /// CR8: an application that ended by itself leaves nothing, and its end is seen.
    #[test]
    fn cr8_c_an_application_that_ends() {
        let folder = Folder::new("ends");
        let mut running = folder.start("sleep 300 &\nexit 3");
        let pid = folder.pid();
        let limit = Instant::now() + Duration::from_secs(10);
        let status = loop {
            if let Some(status) = running.status().unwrap() {
                break status;
            }
            assert!(Instant::now() < limit, "the end was not seen");
            thread::sleep(LOOK);
        };
        assert_eq!(describe(status), "exited with code 3");
        assert!(gone(pid));
    }
}
