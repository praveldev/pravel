//! The files of an application with a window, written by `pravel add app` (section 6.1 of the design of `pravel-app`).

/// The neutral icon of the installers and the window, 512 pixels square.
pub const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

/// The same icon in the format Windows needs.
pub const ICON_ICO: &[u8] = include_bytes!("../assets/icon.ico");

/// The line of `.gitignore` for the files the build of the window writes.
pub const IGNORED: &str = "/gen/schemas";

/// The `build.rs` of an application with a window.
pub fn build_rs() -> String {
    r#"//! Prepares what the window needs from `tauri.conf.json`.

/// Rebuilds when the page changes, and reads the configuration of the window when the feature `desktop` is on.
fn main() {
    println!("cargo:rerun-if-changed=ui");
    if std::env::var_os("CARGO_FEATURE_DESKTOP").is_some() {
        tauri_build::build();
    }
}
"#
    .to_owned()
}

/// The `tauri.conf.json` of the package `package` in version `version`, with the identifier `identifier`.
pub fn tauri_conf(package: &str, version: &str, identifier: &str) -> String {
    format!(
        r#"{{
  "$schema": "https://schema.tauri.app/config/2",
  "productName": "{package}",
  "version": "{version}",
  "identifier": "{identifier}",
  "build": {{
    "frontendDist": "ui"
  }},
  "app": {{
    "withGlobalTauri": true,
    "windows": [],
    "security": {{
      "csp": "default-src 'self'; connect-src ipc: http://ipc.localhost"
    }}
  }},
  "bundle": {{
    "active": true,
    "targets": "all",
    "icon": ["icons/icon.png", "icons/icon.ico"]
  }}
}}
"#
    )
}

/// The `capabilities/default.json`: what the page of the window `main` may use of Tauri.
pub fn capability() -> String {
    r#"{
  "identifier": "default",
  "windows": ["main"],
  "permissions": ["core:default"]
}
"#
    .to_owned()
}

/// The `ui/index.html` of the page. Its script is a file, which the content security policy asks for.
pub fn index_html(package: &str) -> String {
    format!(
        r#"<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <title>{package}</title>
    <script src="app.js" defer></script>
  </head>
  <body>
    <h1>{package}</h1>
    <p id="answer">...</p>
  </body>
</html>
"#
    )
}

/// The `ui/app.js` of the page: calls `app.hello` and shows the answer or the message of the error.
pub fn app_js() -> String {
    r##"const { invoke } = window.__TAURI__.core;

// Calls the command `app.hello` and shows what it answers, or why it refused.
async function greet() {
  const answer = document.querySelector("#answer");
  try {
    answer.textContent = await invoke("app.hello", { name: "World" });
  } catch (error) {
    answer.textContent = error.message;
  }
}

greet();
"##
    .to_owned()
}

/// The `src/app_commands.rs` with the command the page calls.
pub fn app_commands_rs() -> String {
    r#"//! Commands that the page of the window calls.

use pravel_app::commands;

/// Answers the page.
#[commands("app")]
impl AppCommands {
    /// Answers `invoke("app.hello", { name })` with a greeting.
    #[command("hello")]
    pub fn hello(name: String) -> String {
        format!("Hello {name}!")
    }
}
"#
    .to_owned()
}

/// The `src/main.rs` of an application with a window, whose library is `krate` and whose title is `package`.
pub fn main_rs(krate: &str, package: &str) -> String {
    format!(
        r#"//! Entry point of the application.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use {krate}::app_module::AppModule;

/// Installs the logger. `pravel_app` then opens the window and runs the application until it is closed.
#[pravel_app::main(module = AppModule, title = "{package}", desktop(width = 1024, height = 768))]
fn main() {{
    tracing_subscriber::fmt().init();
}}
"#
    )
}
