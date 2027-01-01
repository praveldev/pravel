//! `pravel check`: format, lint and tests in one run, with every problem as data (rules CK1 to CK4). It is made for a
//! program that reads the result, such as an AI assistant, and prints text for people too.

use std::{
    collections::HashSet,
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
};

use serde_json::{Value, json};

use crate::{
    cargo::Cargo, empty_class, folder_loops, plan::shown, project::Project, silent, task::Task,
};

/// The most lines that are kept of a text without a structure, such as what a test printed.
const KEPT_LINES: usize = 20;

/// The name of the step that formats.
const FORMAT: &str = "format";
/// The name of the step that lints.
const LINT: &str = "lint";
/// The name of the step that tests.
const TEST: &str = "test";

/// A place in a source file.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Place {
    /// The file, relative to the workspace when it lies below it, with `/`.
    file: String,
    /// The line, from 1.
    line: u64,
    /// The column, from 1.
    column: u64,
}

impl Place {
    /// Writes the place as rustc does: `file:line:column`.
    fn text(&self) -> String {
        format!("{}:{}:{}", self.file, self.line, self.column)
    }
}

/// One thing to fix or to know.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Problem {
    /// The step that found it.
    step: &'static str,
    /// Whether it makes the check fail; a warning does not.
    error: bool,
    /// The code of the compiler or the name of the lint.
    code: Option<String>,
    /// The name of the test that failed.
    test: Option<String>,
    /// What is wrong.
    message: String,
    /// Where it is.
    place: Option<Place>,
    /// Labels, notes and suggested changes, one text for each.
    details: Vec<String>,
}

impl Problem {
    /// Creates an error of `step` with only a message.
    fn new(step: &'static str, message: impl Into<String>) -> Self {
        Self {
            step,
            error: true,
            code: None,
            test: None,
            message: message.into(),
            place: None,
            details: Vec::new(),
        }
    }

    /// Tells whether this is the same mistake as `other`. The notes may name different files of the compiler.
    fn is_same(&self, other: &Self) -> bool {
        (&self.code, &self.message, &self.place) == (&other.code, &other.message, &other.place)
    }

    /// Returns `error` or `warning`.
    fn level(&self) -> &'static str {
        match self.error {
            true => "error",
            false => "warning",
        }
    }

    /// Returns the problem as JSON, without the fields that have no value.
    fn json(&self) -> Value {
        let mut value = json!({
            "step": self.step,
            "level": self.level(),
            "message": self.message,
        });
        if let Some(fields) = value.as_object_mut() {
            if let Some(code) = &self.code {
                fields.insert("code".to_owned(), json!(code));
            }
            if let Some(test) = &self.test {
                fields.insert("test".to_owned(), json!(test));
            }
            if let Some(place) = &self.place {
                fields.insert("file".to_owned(), json!(place.file));
                fields.insert("line".to_owned(), json!(place.line));
                fields.insert("column".to_owned(), json!(place.column));
            }
            if !self.details.is_empty() {
                fields.insert("details".to_owned(), json!(self.details));
            }
        }
        value
    }

    /// Returns the problem as text for people.
    fn text(&self) -> String {
        let code = self.code.as_ref().map(|code| format!("[{code}]"));
        let test = self.test.as_ref().map(|test| format!("test `{test}`: "));
        let mut text = format!(
            "{}{}: {}{}\n",
            self.level(),
            code.unwrap_or_default(),
            test.unwrap_or_default(),
            self.message
        );
        if let Some(place) = &self.place {
            text.push_str(&format!("  --> {}\n", place.text()));
        }
        for detail in &self.details {
            text.push_str(&format!("  = {}\n", detail.replace('\n', "\n    ")));
        }
        text
    }
}

/// How a step ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// It found no error.
    Passed,
    /// It found one, or its program failed.
    Failed,
    /// It did not run, because the code does not compile or the project cannot be read.
    Skipped,
}

impl State {
    /// Returns the state of a step that succeeded or not.
    fn of(success: bool) -> Self {
        match success {
            true => Self::Passed,
            false => Self::Failed,
        }
    }

    /// Returns the word for the state.
    fn word(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }
}

/// How many tests ended in which way.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Counts {
    /// The tests that passed.
    passed: u64,
    /// The tests that failed.
    failed: u64,
    /// The tests with `#[ignore]`.
    ignored: u64,
}

/// The result of a check.
#[derive(Debug)]
struct Report {
    /// How the format step ended.
    format: State,
    /// How the lint step ended.
    lint: State,
    /// How the test step ended.
    test: State,
    /// The tests that ran.
    tests: Counts,
    /// What was found, in the order of the steps.
    problems: Vec<Problem>,
}

impl Report {
    /// Creates the report of a check in which nothing ran yet.
    fn new() -> Self {
        Self {
            format: State::Skipped,
            lint: State::Skipped,
            test: State::Skipped,
            tests: Counts::default(),
            problems: Vec::new(),
        }
    }

    /// Tells whether every step ran and passed.
    fn ok(&self) -> bool {
        [self.format, self.lint, self.test]
            .iter()
            .all(|state| *state == State::Passed)
    }

    /// Returns the report as JSON.
    fn json(&self) -> Value {
        json!({
            "ok": self.ok(),
            "format": self.format.word(),
            "lint": self.lint.word(),
            "test": self.test.word(),
            "tests": {
                "passed": self.tests.passed,
                "failed": self.tests.failed,
                "ignored": self.tests.ignored,
            },
            "problems": self.problems.iter().map(Problem::json).collect::<Vec<_>>(),
        })
    }

    /// Returns the report as text for people: the problems, then a line for each step.
    fn text(&self) -> String {
        let mut text = String::new();
        for problem in &self.problems {
            text.push_str(&problem.text());
            text.push('\n');
        }
        text.push_str(&format!(
            "format  {}\nlint    {}\ntest    {}",
            self.format.word(),
            self.lint.word(),
            self.test.word()
        ));
        if self.test != State::Skipped {
            text.push_str(&format!(
                " ({} passed, {} failed, {} ignored)",
                self.tests.passed, self.tests.failed, self.tests.ignored
            ));
        }
        text.push('\n');
        text
    }
}

/// What a program printed, and whether it succeeded.
struct Printed {
    /// Whether the exit code was 0.
    success: bool,
    /// Standard output.
    stdout: String,
    /// Standard error.
    stderr: String,
}

/// Runs the check on the workspace of `cwd` and prints the result to `out`, as JSON on one line with `--json`. Returns 0
/// when every step passed, else 1. With `--json` a project that cannot be read is a problem in the result; without it,
/// this fails with a message.
pub fn run(
    task: &Task,
    cargo: &Cargo,
    cwd: &Path,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<u8, String> {
    let mut report = Report::new();
    let result = steps(&mut report, cargo, cwd, err);
    if !task.json {
        result?;
        write!(out, "{}", report.text()).ok();
    } else {
        if let Err(message) = result {
            report.problems.push(Problem::new("project", message));
        }
        writeln!(out, "{}", report.json()).ok();
    }
    Ok(u8::from(!report.ok()))
}

/// Runs the steps and fills `report`. Fails when Cargo cannot start or cannot read the project.
fn steps(
    report: &mut Report,
    cargo: &Cargo,
    cwd: &Path,
    err: &mut dyn Write,
) -> Result<(), String> {
    let project = Project::parse(&cargo.metadata(cwd, false)?)?;
    let root = project.root.as_path();
    let mut start = |name: &str| {
        writeln!(err, "pravel: {name}").ok();
        err.flush().ok();
    };

    start("checking the format");
    let format = capture(cargo, &["fmt", "--all", "--", "--check", "-l"], root)?;
    report.format = State::of(format.success);
    let unformatted = unformatted(&format.stdout, root);
    let format_is_explained = format.success || !unformatted.is_empty();
    report.problems.extend(unformatted);

    start("running clippy");
    let clippy = [
        "clippy",
        "--workspace",
        "--all-targets",
        "--message-format=json",
        "--",
        "-D",
        "warnings",
    ];
    let clippy = capture(cargo, &clippy, root)?;
    let mut found = diagnostics(&clippy.stdout, LINT);
    if !clippy.success && !found.iter().any(|problem| problem.error) {
        found.push(Problem::new(LINT, reason(&clippy.stderr)));
    }
    // A file that does not parse stops rustfmt too; the compiler has said so with the place.
    if !format_is_explained && clippy.success {
        report
            .problems
            .push(Problem::new(FORMAT, reason(&format.stderr)));
    }
    let compiles = !found.iter().any(stops_the_build);
    if !compiles {
        // What is unused is not known yet: the `use` of a provider that a module forgot looks unused, and removing it
        // would be wrong.
        found.retain(stops_the_build);
    }
    found.extend(own_findings(&project));
    report.lint = State::of(!found.iter().any(|problem| problem.error));
    report.problems.extend(found);
    if !compiles {
        return Ok(());
    }

    start("running the tests");
    let test = [
        "test",
        "--workspace",
        "--no-fail-fast",
        "--message-format=json",
    ];
    let test = capture(cargo, &test, root)?;
    report.test = State::of(test.success);
    let mut found: Vec<Problem> = diagnostics(&test.stdout, TEST);
    // The lint step told the warnings already.
    found.retain(|problem| problem.error);
    let (counts, failed) = tests(&test.stdout);
    report.tests = counts;
    found.extend(failed);
    if !test.success && found.is_empty() {
        found.push(Problem::new(TEST, reason(&test.stderr)));
    }
    report.problems.extend(found);
    Ok(())
}

/// Runs `cargo` in `dir` and returns what it printed, without colours. Fails when it cannot start.
fn capture(cargo: &Cargo, args: &[&str], dir: &Path) -> Result<Printed, String> {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let output = cargo
        .command(&args, dir)
        .env("CARGO_TERM_COLOR", "never")
        .stdin(Stdio::null())
        .output()
        .map_err(|error| cargo.unavailable(&error))?;
    Ok(Printed {
        success: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// Returns a path relative to `root` when it lies below it, with `/`.
fn relative(path: &str, root: &Path) -> String {
    // rustfmt writes the long form of a path on Windows.
    let path = PathBuf::from(path.strip_prefix(r"\\?\").unwrap_or(path));
    shown(path.strip_prefix(root).unwrap_or(&path))
}

/// Reads the list of files that rustfmt would change.
fn unformatted(stdout: &str, root: &Path) -> Vec<Problem> {
    let mut seen = HashSet::new();
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && seen.insert(*line))
        .map(|line| {
            let message = format!(
                "`{}` is not formatted. Run `pravel format`",
                relative(line, root)
            );
            Problem::new(FORMAT, message)
        })
        .collect()
}

/// Returns why a program failed, from its standard error: from the first line that starts with `error`, else the last
/// lines.
fn reason(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().collect();
    let from = lines.iter().position(|line| line.starts_with("error"));
    let kept: Vec<&str> = match from {
        Some(from) => lines.into_iter().skip(from).take(KEPT_LINES).collect(),
        None => last_lines(&lines).to_vec(),
    };
    let text = kept.join("\n").trim().to_owned();
    match text.is_empty() {
        true => "the program failed without a message".to_owned(),
        false => text.trim_start_matches("error: ").to_owned(),
    }
}

/// Returns the last lines of a text, as many as are kept.
fn last_lines<'a, 'b>(lines: &'a [&'b str]) -> &'a [&'b str] {
    let from = lines.len().saturating_sub(KEPT_LINES);
    lines.get(from..).unwrap_or_default()
}

/// Tells whether the code does not compile because of this problem. A lint has a name; an error of the compiler has a
/// code such as `E0277`, and one of a macro or of the parser has none.
fn stops_the_build(problem: &Problem) -> bool {
    problem.error
        && problem.code.as_ref().is_none_or(|code| {
            code.strip_prefix('E')
                .is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit()))
        })
}

/// Reads the messages of the compiler from the lines that Cargo prints with `--message-format=json`. A message that comes
/// once for the library and once for its tests is returned once.
fn diagnostics(stdout: &str, step: &'static str) -> Vec<Problem> {
    let mut found: Vec<Problem> = Vec::new();
    for line in stdout
        .lines()
        .filter(|line| line.starts_with("{\"reason\":"))
    {
        let Ok(line) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some(problem) = line
            .get("message")
            .and_then(|message| diagnostic(message, step))
            && !found.iter().any(|known| known.is_same(&problem))
        {
            found.push(problem);
        }
    }
    found
}

/// Reads one message of the compiler. Returns `None` for a summary such as `aborting due to 2 previous errors`.
fn diagnostic(message: &Value, step: &'static str) -> Option<Problem> {
    let text = |value: &Value, key: &str| value.get(key).and_then(Value::as_str).map(plain);
    let level = text(message, "level")?;
    let error = level.starts_with("error");
    if !error && level != "warning" {
        return None;
    }
    let mut problem = Problem::new(step, text(message, "message")?);
    problem.error = error;
    problem.code = message.pointer("/code").and_then(|code| text(code, "code"));
    let spans = message.get("spans").and_then(Value::as_array);
    for span in spans.into_iter().flatten() {
        let place = place(span);
        let label = text(span, "label").filter(|label| !label.is_empty());
        let primary = span.get("is_primary") == Some(&Value::Bool(true));
        if primary && problem.place.is_none() {
            problem.place = place;
            // What the compiler expected comes first: the message is often only `mismatched types`.
            problem.details.splice(..0, label);
        } else if let Some(label) = label {
            let place = place.map(|place| format!("{}: ", place.text()));
            problem
                .details
                .push(format!("{}{label}", place.unwrap_or_default()));
        }
    }
    // Cargo repeats the number of errors as a message without a place and a code.
    let summary = ["aborting due to ", "could not compile "];
    let counted = problem.message.ends_with(" emitted") || problem.message.ends_with(" emitted)");
    if problem.place.is_none()
        && problem.code.is_none()
        && (counted
            || summary
                .iter()
                .any(|start| problem.message.starts_with(start)))
    {
        return None;
    }
    let children = message.get("children").and_then(Value::as_array);
    for child in children.into_iter().flatten() {
        problem.details.extend(note(child));
    }
    Some(problem)
}

/// Removes the modules that the macros of pravel generate from the paths in a text: a user cannot write
/// `cats::__pravel_no_constructor_Cats_1f::Cats`, but `cats::Cats`.
fn plain(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("__pravel_") {
        plain.push_str(before);
        let name = after.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
        match name.strip_prefix("::") {
            Some(tail) => rest = tail,
            None => {
                plain.push_str("__pravel_");
                rest = after;
            }
        }
    }
    plain.push_str(rest);
    plain
}

/// Reads a note or a help below a message, with the change it suggests. Returns `None` for one that does not help to fix
/// the code: where a lint is documented and why it is on, and how the traits inside pravel led to the error.
fn note(child: &Value) -> Option<String> {
    let message = plain(child.get("message").and_then(Value::as_str)?);
    let level = child.get("level").and_then(Value::as_str)?;
    let is_noise = message.starts_with("for further information visit")
        || message.contains("implied by `-D warnings`")
        || message.contains("on by default")
        || message.contains("to override `-D warnings`")
        || message.contains("__Pravel")
        || message.starts_with("the following other types implement trait `pravel::")
        || message.starts_with("required by a bound in `pravel::")
        || message.starts_with("the full name for the type has been written to")
        || message.starts_with("consider using `--verbose`");
    if is_noise {
        return None;
    }
    let mut text = format!("{level}: {message}");
    let spans = child.get("spans").and_then(Value::as_array);
    for span in spans.into_iter().flatten() {
        let Some(place) = place(span).map(|place| place.text()) else {
            continue;
        };
        match span.get("suggested_replacement").and_then(Value::as_str) {
            Some("") => text.push_str(&format!("\nat {place} remove this")),
            Some(new) => text.push_str(&format!("\nat {place} write `{}`", new.trim_end())),
            None => text.push_str(&format!("\nat {place}")),
        }
    }
    Some(text)
}

/// Returns the place of a span of the compiler. Inside a macro of another crate it is where the macro is used.
fn place(span: &Value) -> Option<Place> {
    let mut span = span;
    loop {
        let file = span.get("file_name").and_then(Value::as_str)?;
        let outside = Path::new(file).is_absolute() || file.starts_with(['<', '/']);
        match span.pointer("/expansion/span") {
            Some(outer) if outside => span = outer,
            _ => {
                return Some(Place {
                    file: shown(Path::new(file)),
                    line: span.get("line_start").and_then(Value::as_u64)?,
                    column: span.get("column_start").and_then(Value::as_u64)?,
                });
            }
        }
    }
}

/// Returns what `pravel lint` finds beside clippy: empty classes, which are errors, folders that use each other, hooks
/// that never run and global modules that nobody imports.
fn own_findings(project: &Project) -> Vec<Problem> {
    let root = project.root.as_path();
    let place = |file: &Path, line: usize, column: usize| Place {
        file: shown(file.strip_prefix(root).unwrap_or(file)),
        line: u64::try_from(line).unwrap_or(u64::MAX),
        column: u64::try_from(column).unwrap_or(u64::MAX),
    };
    let members = project.members();
    let mut found = Vec::new();
    for text in members
        .iter()
        .filter_map(|member| folder_loops::unusable_allowed_loops(member))
    {
        let mut problem = Problem::new(LINT, text.trim().trim_start_matches("warning: "));
        problem.error = false;
        found.push(problem);
    }
    for one in folder_loops::find(&members) {
        let mut places = one
            .places()
            .map(|(file, line, column)| place(file, line, column));
        let mut problem = Problem::new(LINT, one.message());
        problem.error = false;
        problem.place = places.next();
        problem.details = places
            .map(|place| format!("{}: and here", place.text()))
            .collect();
        found.push(problem);
    }
    for one in silent::find(&members) {
        let mut problem = Problem::new(LINT, one.message.clone());
        problem.error = false;
        problem.place = Some(place(&one.file, one.line, one.column));
        problem.code = Some(one.code.to_owned());
        found.push(problem);
    }
    for one in empty_class::find(&members, &members) {
        let mut problem = Problem::new(LINT, one.message());
        problem.place = Some(place(&one.file, one.line, one.column));
        // It has a name like a lint: the code compiles, so the tests still run.
        problem.code = Some("pravel::empty_class".to_owned());
        found.push(problem);
    }
    found
}

/// Reads the output of the test programs: how many tests ended in which way, and those that failed.
fn tests(stdout: &str) -> (Counts, Vec<Problem>) {
    let mut counts = Counts::default();
    let mut found = Vec::new();
    // What the tests of one program printed: the name and the lines.
    let mut sections: Vec<(&str, Vec<&str>)> = Vec::new();
    let mut names: Vec<&str> = Vec::new();
    let mut inside = false;
    for line in stdout.lines() {
        if let Some(result) = line.strip_prefix("test result: ") {
            counts.passed += count(result, "passed");
            counts.failed += count(result, "failed");
            counts.ignored += count(result, "ignored");
            for name in names.drain(..) {
                let printed = sections.iter().find(|(of, _)| *of == name);
                let printed = printed.map(|(_, lines)| lines.as_slice());
                found.push(failed_test(name, printed.unwrap_or_default()));
            }
            sections.clear();
            inside = false;
        } else if let Some(name) = line
            .strip_prefix("---- ")
            .and_then(|rest| rest.strip_suffix(" stdout ----"))
        {
            sections.push((name, Vec::new()));
            inside = true;
        } else if line == "failures:" {
            inside = false;
        } else if inside {
            if let Some((_, lines)) = sections.last_mut() {
                lines.push(line);
            }
        } else if let Some(name) = line
            .strip_prefix("test ")
            .and_then(|rest| rest.strip_suffix(" ... FAILED"))
        {
            names.push(name.strip_suffix(" - should panic").unwrap_or(name));
        }
    }
    (counts, found)
}

/// Reads the number before `word` in `FAILED. 3 passed; 1 failed; 0 ignored; ..`.
fn count(result: &str, word: &str) -> u64 {
    result
        .split([';', '.'])
        .filter_map(|part| part.trim().strip_suffix(word))
        .find_map(|number| number.trim().parse().ok())
        .unwrap_or(0)
}

/// Describes a test that failed from what it printed: the message of its panic with the place, else all of it. What it
/// printed before the panic is a detail.
fn failed_test(name: &str, lines: &[&str]) -> Problem {
    let own = format!("thread '{name}'");
    let panicked = |line: &&str| line.starts_with("thread '") && line.contains(" panicked at ");
    let at = lines
        .iter()
        .position(|line| panicked(line) && line.starts_with(&own))
        .or_else(|| lines.iter().position(panicked));
    let end = |line: &&&str| {
        !line.starts_with("note: run with `RUST_BACKTRACE")
            && !line.starts_with("stack backtrace:")
            && !panicked(line)
    };
    let (before, message, place) = match at {
        Some(at) => {
            let (before, rest) = lines.split_at(at);
            let message: Vec<&str> = rest.iter().skip(1).take_while(end).copied().collect();
            let header = rest
                .first()
                .and_then(|line| line.split_once(" panicked at "));
            (before, message, header.and_then(|(_, at)| place_of(at)))
        }
        None => (Default::default(), last_lines(lines).to_vec(), None),
    };
    let message = message.join("\n").trim().to_owned();
    let mut problem = Problem::new(
        TEST,
        match message.is_empty() {
            true => "the test failed".to_owned(),
            false => message,
        },
    );
    // The place of a panic in an example of the documentation is one in a file that Cargo wrote.
    problem.place = example_place(name).or(place);
    let printed = last_lines(before).join("\n").trim().to_owned();
    if !printed.is_empty() {
        problem.details.push(format!("printed: {printed}"));
    }
    problem.test = Some(name.to_owned());
    problem
}

/// Reads `src/a.rs:3:5:`, as a panic writes its place.
fn place_of(text: &str) -> Option<Place> {
    let mut parts = text.trim_end_matches(':').rsplitn(3, ':');
    let column = parts.next()?.parse().ok()?;
    let line = parts.next()?.parse().ok()?;
    let file = shown(Path::new(parts.next()?));
    Some(Place { file, line, column })
}

/// Reads the place from the name of a test of the documentation, such as `src/lib.rs - cats::find (line 12)`.
fn example_place(name: &str) -> Option<Place> {
    let (file, rest) = name.split_once(" - ")?;
    let (_, line) = rest.rsplit_once("(line ")?;
    let line = line.split(')').next()?.parse().ok()?;
    file.ends_with(".rs").then(|| Place {
        file: shown(Path::new(file)),
        line,
        column: 1,
    })
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    /// Reads messages of the compiler, wrapped as Cargo prints them: `reason` comes first.
    fn read(messages: &[Value]) -> Vec<Problem> {
        let lines: Vec<String> = messages
            .iter()
            .map(|message| format!("{{\"reason\":\"compiler-message\",\"message\":{message}}}"))
            .collect();
        diagnostics(&lines.join("\n"), LINT)
    }

    /// Creates a span of the compiler.
    fn span(file: &str, line: u64, label: Value, primary: bool) -> Value {
        json!({
            "file_name": file, "line_start": line, "column_start": 5, "label": label, "is_primary": primary,
            "expansion": null, "suggested_replacement": null,
        })
    }

    /// CK2: an error has its code, place, labels and the suggested change; it is told once, and the summary is left out.
    #[test]
    fn ck2_a_message_of_the_compiler() {
        let mut change = span("src\\cats.rs", 3, Value::Null, true);
        change["suggested_replacement"] = json!(".to_owned()");
        let error = json!({
            "level": "error", "message": "mismatched types", "code": {"code": "E0308"},
            "spans": [
                span("src\\cats.rs", 2, json!("expected because of this"), false),
                span("src\\cats.rs", 3, json!("expected `String`, found `&str`"), true),
            ],
            "children": [
                {"level": "help", "message": "try this", "spans": [change]},
                {"level": "note", "message": "`-D dead-code` implied by `-D warnings`", "spans": []},
            ],
        });
        let summary = json!({
            "level": "error", "message": "aborting due to 1 previous error", "code": null, "spans": [], "children": [],
        });
        let found = read(&[error.clone(), error, summary]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(
            found[0].json(),
            json!({
                "step": "lint", "level": "error", "code": "E0308", "message": "mismatched types",
                "file": "src/cats.rs", "line": 3, "column": 5,
                "details": [
                    "expected `String`, found `&str`",
                    "src/cats.rs:2:5: expected because of this",
                    "help: try this\nat src/cats.rs:3:5 write `.to_owned()`",
                ],
            })
        );
        assert!(stops_the_build(&found[0]));
    }

    /// CK3: the tests run when only a lint failed, and not after an error of a macro, which has no code.
    #[test]
    fn ck3_what_stops_the_tests() {
        let mut problem = Problem::new(LINT, "x");
        assert!(stops_the_build(&problem));
        for lint in ["dead_code", "clippy::unwrap_used", "pravel::empty_class"] {
            problem.code = Some(lint.to_owned());
            assert!(!stops_the_build(&problem), "{lint}");
        }
        problem.code = Some("E0277".to_owned());
        assert!(stops_the_build(&problem));
        problem.error = false;
        assert!(!stops_the_build(&problem));
    }

    /// CK2: names that a macro of pravel generated are not shown, nor how its traits led to the error.
    #[test]
    fn ck2_generated_names() {
        assert_eq!(
            plain("add `cats::__pravel_no_constructor_Cats_37d::Cats` to `providers`"),
            "add `cats::Cats` to `providers`"
        );
        assert_eq!(plain("`__pravel_main` and `x`"), "`__pravel_main` and `x`");
        for text in [
            "required for `(Arc<Cats>,)` to implement `pravel::ResolveAll<cats::__PravelCatsModuleScope, (_,)>`",
            "the following other types implement trait `pravel::ResolveAll<S, V>`:\n  `()`",
        ] {
            assert_eq!(note(&json!({"level": "note", "message": text})), None);
        }
    }

    /// CK2: a message inside a macro of the standard library is placed where the macro is used.
    #[test]
    fn ck2_the_place_of_a_macro() {
        let mut inner = span("/rustc/abc/library/std/src/macros.rs", 9, Value::Null, true);
        inner["expansion"] = json!({"span": span("src/main.rs", 4, Value::Null, false)});
        assert_eq!(place(&inner).unwrap().text(), "src/main.rs:4:5");
    }

    /// CK4: failed tests of two programs with the same name keep their own message, place and output.
    #[test]
    fn ck4_failed_tests() {
        let output = r"
running 3 tests
test a ... ok
test cats::find ... FAILED
test slow ... ignored

failures:

---- cats::find stdout ----
asked for 7

thread 'cats::find' (188) panicked at src\cats.rs:10:9:
assertion `left == right` failed
  left: 1
 right: 2
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace


failures:
    cats::find

test result: FAILED. 1 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s

running 2 tests
test cats::find ... FAILED
test src\lib.rs - cats (line 12) ... FAILED

failures:

---- cats::find stdout ----
Error: NotFound

failures:
    cats::find

test result: FAILED. 0 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
";
        let (counts, found) = tests(output);
        assert_eq!(
            counts,
            Counts {
                passed: 1,
                failed: 3,
                ignored: 1
            }
        );
        assert_eq!(
            found[0].json(),
            json!({
                "step": "test", "level": "error", "test": "cats::find",
                "message": "assertion `left == right` failed\n  left: 1\n right: 2",
                "file": "src/cats.rs", "line": 10, "column": 9, "details": ["printed: asked for 7"],
            })
        );
        assert_eq!(found[1].message, "Error: NotFound");
        assert_eq!(found[1].place, None);
        assert_eq!(found[2].message, "the test failed");
        assert_eq!(found[2].place.as_ref().unwrap().text(), "src/lib.rs:12:1");
        assert_eq!(found.len(), 3);
    }

    /// CK2: Cargo's own failure is told from its `error` line on.
    #[test]
    fn ck2_a_failure_of_cargo() {
        let stderr =
            "    Updating index\nerror: no matching package named `x` found\nrequired by `y`\n";
        assert_eq!(
            reason(stderr),
            "no matching package named `x` found\nrequired by `y`"
        );
        assert_eq!(reason("one\ntwo\n"), "one\ntwo");
        assert_eq!(reason(""), "the program failed without a message");
    }
}
