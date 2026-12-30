//! `pravel`: the command line tool of pravel. It creates an application, generates modules, controllers, services,
//! providers, guards and resources, and starts, builds and tests a project through Cargo. It opens no connection and
//! never overwrites a file (see the design notes).

mod agents;
mod app;
mod app_templates;
mod blocks;
mod cargo;
mod check;
mod commands;
mod edit;
mod empty_class;
mod folder_loops;
mod info;
mod manifest;
mod names;
mod plan;
mod process;
mod project;
mod signals;
mod sources;
mod task;
mod templates;
mod tool;
mod watch;
mod workspace;

use std::process::ExitCode;

/// Runs the command given on the command line and turns the result into the exit code.
fn main() -> ExitCode {
    let args: Result<Vec<String>, _> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.into_string())
        .collect();
    let (Ok(args), Ok(cwd)) = (args, std::env::current_dir()) else {
        eprintln!("error: the arguments and the current folder must be valid UTF-8 and readable");
        return ExitCode::from(2);
    };
    let code = commands::run(&args, &cwd, &mut std::io::stdout(), &mut std::io::stderr());
    ExitCode::from(code)
}
