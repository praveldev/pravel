//! `pravel info` with the real Cargo, on sources that are read and never built (rules IN1 to IN4).

// Clippy allows `unwrap` in test functions only, not in the helpers they share.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::{fs, path::PathBuf, process::Command};

use serde_json::{Value, json};

/// The library of the application: a feature with what `#[module]` and `#[controller]` can hold.
const CATS: &str = r#"//! The cats.

/// Finds cats.
#[injectable]
impl CatsService {
    fn constructor(repository: CatsRepository, clock: Arc<dyn Clock>);
}

/// Stores cats.
#[injectable]
pub struct CatsRepository {
    database: Arc<Database<Main>>,
    count: usize,
}

/// Lets some in.
#[injectable]
impl CanActivate for RolesGuard {
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

/// Serves the cats.
#[controller("/cats/", version = "1")]
#[use_guards(RolesGuard)]
impl CatsController {
    fn constructor(cats: CatsService);

    /// Finds one.
    #[get(":id")]
    #[version("2", VERSION_NEUTRAL)]
    #[use_pipes(ParseIntPipe, Trim::<Main>::new())]
    pub async fn find_one(id: i64) -> Result<i64> {
        Ok(id)
    }

    /// Creates one.
    #[post]
    pub async fn create() {}

    /// Lists those of a place that is a constant.
    #[get(PLACES)]
    pub async fn places() {}

    /// Adds.
    #[message_pattern("sum")]
    pub async fn sum() {}
}

/// Is in no module.
#[controller]
impl LostController {}

/// The cats.
#[module(
    imports = [DatabaseModule<Main>],
    controllers = [CatsController],
    providers = [
        CatsService,
        crate::cats::CatsRepository,
        { provide: dyn Clock, use_class: SystemClock },
        { provide: Config, use_factory: |a: Arc<A>, b: Arc<B>| async move { Config::of(a, b) }, inject: [A, B] },
    ],
)]
pub struct CatsModule;

/// The log of every module.
#[global]
#[module(providers = [Log], exports = [Log])]
pub struct LogModule;

#[module]
impl LogModule {
    async fn on_module_init() -> Result<()> {
        Ok(())
    }
}

/// Written by hand.
pub struct PlainModule;
impl Module for PlainModule {
    type Imports = ();
}

#[cfg(test)]
mod tests {
    #[module(controllers = [LostController])]
    struct TestModule;
}
"#;

/// The binary of the application.
const MAIN: &str = r#"//! Starts it.

#[pravel::main]
async fn main() -> Result<(), AppError> {
    let mut app = Factory::create::<CatsModule>().await?;
    app.set_global_prefix("api");
    app.listen(3000).await
}
"#;

/// A folder with an application. It is removed when the test ends.
struct Sandbox(PathBuf);

impl Sandbox {
    /// Creates the application with this library.
    fn new(test: &str, cats: &str) -> Self {
        let root = std::env::temp_dir().join(format!("pravel-info-{test}-{}", std::process::id()));
        fs::remove_dir_all(&root).ok();
        fs::create_dir_all(root.join("src")).unwrap();
        let manifest = "[package]\nname = \"shop\"\nversion = \"0.3.0\"\nedition = \"2024\"\n\n[dependencies]\npravel = \"1\"\npravel-orm = \"1\"\n\n[dev-dependencies]\npravel-testing = \"1\"\n";
        fs::write(root.join("Cargo.toml"), manifest).unwrap();
        fs::write(root.join("src/lib.rs"), "//! A shop.\npub mod cats;\n").unwrap();
        fs::write(root.join("src/cats.rs"), cats).unwrap();
        fs::write(root.join("src/main.rs"), MAIN).unwrap();
        Self(root)
    }

    /// Runs `pravel info` and returns the exit code and standard output.
    fn info(&self, args: &[&str]) -> (i32, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_pravel"))
            .arg("info")
            .args(args)
            .current_dir(&self.0)
            .env("CARGO", env!("CARGO"))
            .env("CARGO_NET_OFFLINE", "true")
            .output()
            .unwrap();
        let code = output.status.code().unwrap();
        (code, String::from_utf8(output.stdout).unwrap())
    }

    /// Runs `pravel info --json` and returns the exit code and the result, which must be one line.
    fn json(&self) -> (i32, Value) {
        let (code, stdout) = self.info(&["--json"]);
        assert_eq!(stdout.lines().count(), 1, "{stdout}");
        (code, serde_json::from_str(&stdout).unwrap())
    }
}

impl Drop for Sandbox {
    /// Removes the folder.
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

/// IN1, IN2: the modules with their lists as they are written, and what changes every route. Tests are left out.
#[test]
fn in1_modules_and_settings() {
    let sandbox = Sandbox::new("modules", CATS);
    let (code, info) = sandbox.json();
    assert_eq!(code, 0, "{info}");
    assert_eq!(info["package"], "shop");
    assert_eq!(info["extensions"], json!(["pravel-orm"]));
    assert_eq!(
        info["settings"],
        json!([{"call": "set_global_prefix(\"api\")", "file": "src/main.rs", "line": 6}])
    );
    let modules = info["modules"].as_array().unwrap();
    assert_eq!(modules.len(), 3, "{info}");
    assert_eq!(modules[0]["name"], "CatsModule");
    assert_eq!(modules[0]["file"], "src/cats.rs");
    assert_eq!(modules[0]["imports"], json!(["DatabaseModule<Main>"]));
    assert_eq!(
        modules[0]["providers"],
        json!([
            "CatsService",
            "crate::cats::CatsRepository",
            {"provide": "dyn Clock", "use_class": "SystemClock"},
            {
                "provide": "Config",
                "use_factory": "|a: Arc<A>, b: Arc<B>| async move { Config::of(a, b) }",
                "inject": "[A, B]",
            },
        ])
    );
    assert_eq!(modules[0].get("global"), None);
    assert_eq!(modules[1]["name"], "LogModule");
    assert_eq!(modules[1]["global"], true);
    assert_eq!(modules[1]["exports"], json!(["Log"]));
    assert_eq!(modules[2]["name"], "PlainModule");
    assert_eq!(modules[2]["by_hand"], true);
}

/// IN3: the classes with what they need, and a controller that no module lists.
#[test]
fn in3_classes() {
    let sandbox = Sandbox::new("classes", CATS);
    let (_, info) = sandbox.json();
    let class = |name: &str| {
        let classes = info["classes"].as_array().unwrap();
        classes.iter().find(|one| one["name"] == name).unwrap()
    };
    assert_eq!(info["classes"].as_array().unwrap().len(), 5, "{info}");
    assert_eq!(
        class("CatsService")["needs"],
        json!(["CatsRepository", "dyn Clock"])
    );
    let repository = class("CatsRepository");
    assert_eq!(repository["needs"], json!(["Database<Main>"]));
    assert_eq!(repository["listed_in"], json!(["CatsModule"]));
    assert_eq!(class("RolesGuard")["implements"], json!(["CanActivate"]));
    assert_eq!(class("CatsController")["guards"], json!(["RolesGuard"]));
    assert_eq!(class("LostController")["listed_in"], json!([]));
    let (_, text) = sandbox.info(&[]);
    assert!(
        text.contains("  in no module: it does nothing until one lists it\n"),
        "{text}"
    );
}

/// IN4: the routes with their whole path, versions and enhancers. A path that is no string is shown as it is written.
#[test]
fn in4_routes() {
    let sandbox = Sandbox::new("routes", CATS);
    let (_, info) = sandbox.json();
    let classes = info["classes"].as_array().unwrap();
    let cats = classes.iter().find(|one| one["name"] == "CatsController");
    assert_eq!(
        cats.unwrap()["routes"],
        json!([
            {
                "method": "GET", "path": "/cats/:id", "handler": "find_one", "line": 34,
                "versions": ["2", "VERSION_NEUTRAL"], "pipes": ["ParseIntPipe", "Trim::<Main>::new()"],
            },
            {"method": "POST", "path": "/cats", "handler": "create", "line": 40, "versions": ["1"]},
            {"method": "GET", "path": "/cats/<PLACES>", "handler": "places", "line": 44, "versions": ["1"]},
            {"kind": "message", "pattern": "sum", "handler": "sum", "line": 48},
        ])
    );
    let (_, text) = sandbox.info(&["shop"]);
    assert!(
        text.contains("  POST /cats -> create, line 40; versions: 1\n"),
        "{text}"
    );
}

/// IN1: a source that does not parse gives an error in both forms.
#[test]
fn in1_a_source_that_does_not_parse() {
    let sandbox = Sandbox::new("broken", "fn broken( {\n");
    let (code, info) = sandbox.json();
    assert_eq!(code, 1);
    assert!(
        info["error"].as_str().unwrap().contains("`pravel check`"),
        "{info}"
    );
    assert_eq!(sandbox.info(&[]), (1, String::new()));
}
