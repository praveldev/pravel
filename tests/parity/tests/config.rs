//! `pravel-config` against `ConfigModule` of `@nestjs/config`.
//!
//! The package is not installed and nothing was recorded. From `docs.nestjs.com/techniques/configuration`: a
//! variable of the process wins over the files, and of two files the first one wins.
//!
//! `set_var` is `unsafe`, so the process variable is one that cargo sets for every test, `CARGO_PKG_NAME`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{fs, path::PathBuf};

use pravel_config::{ConfigModuleOptions, ConfigService};

/// Writes a file of this test and returns its path.
fn file(name: &str, content: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("parity-{name}.env"));
    fs::write(&path, content).unwrap();
    path
}

/// Reads one setting of a service as text.
fn text(service: &ConfigService, name: &str) -> Option<String> {
    service.get::<String>(name).unwrap()
}

/// CF-1: the process wins over every file, the first file over the second, and each file adds what only it has.
#[test]
fn process_wins_over_files_and_the_first_file_wins() {
    let first = file("first", "CARGO_PKG_NAME=first\nPARITY_BOTH=first\n");
    let second = file("second", "PARITY_BOTH=second\nPARITY_SECOND=second\n");
    let options = ConfigModuleOptions::new().env_file_path([first, second]);
    let service = ConfigService::load(&options).unwrap();
    assert_eq!(
        text(&service, "CARGO_PKG_NAME").as_deref(),
        Some("pravel-parity")
    );
    assert_eq!(text(&service, "PARITY_BOTH").as_deref(), Some("first"));
    assert_eq!(text(&service, "PARITY_SECOND").as_deref(), Some("second"));
}

/// CF-2 and CF-4: a missing file is skipped, and `$` is an ordinary character.
#[test]
fn a_missing_file_is_skipped_and_dollar_is_kept() {
    let present = file("dollar", "PARITY_DOLLAR=a$HOME\n");
    let options =
        ConfigModuleOptions::new().env_file_path([PathBuf::from("/no/such/.env"), present]);
    let service = ConfigService::load(&options).unwrap();
    assert_eq!(text(&service, "PARITY_DOLLAR").as_deref(), Some("a$HOME"));
}
