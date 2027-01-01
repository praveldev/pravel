//! `pravel`: the command line tool of pravel. It creates an application, generates modules, controllers, services,
//! providers, guards and resources, and starts, builds and tests a project through Cargo. It also writes migrations, and
//! runs them and queries through a tool of the application; it opens no connection of its own. A new file never takes
//! the place of one that exists. What it changes in a file of yours is a line it says it adds, and `update --skills`
//! replaces a skill only while it is as pravel wrote it, or with `--force`, which keeps a copy (see the design notes).

mod agents;
mod app;
mod app_templates;
mod blocks;
mod cargo;
mod check;
mod commands;
mod database;
mod edit;
mod empty_class;
mod fields;
mod folder_loops;
mod info;
mod manifest;
mod names;
mod orm;
mod plan;
mod process;
mod project;
mod resolve;
mod resource;
mod resource_templates;
mod schema;
mod signals;
mod silent;
mod skills;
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
