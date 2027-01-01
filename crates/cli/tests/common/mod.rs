//! What the tests that build a whole application share: where the extensions are and how an application takes the
//! framework from this copy.

use std::{
    fs,
    path::{Path, PathBuf},
};

/// The folder of the extensions: `PRAVEL_EXTENSIONS_DIR`, or the one beside this repository.
pub fn extensions() -> PathBuf {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = std::env::var_os("PRAVEL_EXTENSIONS_DIR")
        .map_or_else(|| repository.join("../extensions"), PathBuf::from);
    plain(&dir)
}

/// The absolute path of a folder with `/`, without the `\\?\` that Windows puts before it.
pub fn plain(dir: &Path) -> PathBuf {
    let real = fs::canonicalize(dir).unwrap();
    let text = real.to_str().unwrap();
    PathBuf::from(
        text.strip_prefix(r"\\?\")
            .unwrap_or(text)
            .replace('\\', "/"),
    )
}

/// Makes the application at `app` take `pravel` from this copy, and `pravel-openapi` from the extensions. The extensions
/// take both from Git, and each must be one crate.
pub fn patch_pravel(app: &Path) {
    let crates = plain(&Path::new(env!("CARGO_MANIFEST_DIR")).join(".."));
    let mut manifest = fs::read_to_string(app.join("Cargo.toml")).unwrap();
    manifest.push_str(&format!(
        "\n[patch.\"{}\"]\npravel = {{ path = '{}' }}\npravel-testing = {{ path = '{}' }}\n",
        env!("CARGO_PKG_REPOSITORY"),
        crates.join("pravel").display(),
        crates.join("testing").display(),
    ));
    let repository = env!("CARGO_PKG_REPOSITORY");
    let owner = repository
        .rsplit_once('/')
        .map_or(repository, |(owner, _)| owner);
    manifest.push_str(&format!(
        "\n[patch.\"{owner}/openapi\"]\npravel-openapi = {{ path = '{}' }}\n",
        extensions().join("openapi").display(),
    ));
    fs::write(app.join("Cargo.toml"), manifest).unwrap();
}
