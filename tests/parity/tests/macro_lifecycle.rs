//! The 0.1 scenarios of rules M, L and F with macro modules, whose hooks are found by type.
//!
//! The expected orders are those of `modules.rs` and `lifecycle.rs`, where the NestJS sources are listed.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use pravel::prelude::*;
use pravel_parity::*;

/// Hooks that run during `init`, in phase order.
const INIT: [&str; 2] = ["on_module_init", "on_application_bootstrap"];

/// Hooks that run during `close`, in phase order.
const SHUTDOWN: [&str; 3] = [
    "on_module_destroy",
    "before_application_shutdown",
    "on_application_shutdown",
];

/// Lists the events of phases that each run for all `names`, in order.
fn phases(names: &[&str], hooks: &[&str]) -> Vec<String> {
    let of_hook = |hook| names.iter().map(move |name| format!("{name} {hook}"));
    hooks.iter().flat_map(of_hook).collect()
}

/// Service whose creation and destruction are recorded.
struct Shared;

#[injectable]
impl Shared {
    /// Records the creation.
    fn new() -> Self {
        record("create Shared");
        Self
    }
}

impl Drop for Shared {
    /// Records the destruction.
    fn drop(&mut self) {
        record("drop Shared");
    }
}

/// Module at the bottom of the graphs.
#[module(providers = [Shared], exports = [Shared])]
struct C;

/// Module importing [`C`].
#[module(imports = [C])]
struct A {
    shared: Arc<Shared>,
}

/// Module importing nothing.
#[module()]
struct B;

/// Second module importing [`C`].
#[module(imports = [C])]
struct D {
    shared: Arc<Shared>,
}

/// Root of C below A, and B.
#[module(imports = [A, B])]
struct Chain;

/// Root importing C both directly and through A.
#[module(imports = [C, A])]
struct LongestPath;

journal_hooks!(A => "A", B => "B", C => "C", Chain => "R", LongestPath => "R");

/// Provider naming a module, to record when the module is created.
struct Created<const MODULE: char>;

#[injectable]
impl<const MODULE: char> Created<MODULE> {
    /// Records the creation.
    fn new() -> Self {
        record(format!("create {MODULE}"));
        Self
    }
}

/// First import of the root.
#[module(providers = [Created<'A'>])]
struct First;

/// Second import of the root.
#[module(providers = [Created<'B'>])]
struct Second;

/// Root created last.
#[module(imports = [First, Second], providers = [Created<'R'>])]
struct Ordered;

/// M1: in a diamond, the shared module is created once and both importers hold the same instance.
#[tokio::test]
async fn m1_a_diamond_macro() {
    start_journal();
    let shared = Arc::new(C::create(()).await.unwrap());
    let a = A::create((shared.clone(),)).await.unwrap();
    let d = D::create((shared,)).await.unwrap();
    assert!(Arc::ptr_eq(&a.shared, &d.shared));

    /// Root of the diamond.
    #[module(imports = [A, D])]
    struct Diamond;
    let app = launch::<Diamond>().await;
    assert_eq!(take_journal(), ["create Shared"]);
    drop(app);
}

/// M2: imports are created before the importer, from left to right.
#[tokio::test]
async fn m2_a_creation_order_macro() {
    launch::<Ordered>().await;
    assert_eq!(take_journal(), ["create A", "create B", "create R"]);
}

/// Provider that cannot be created.
struct Broken;

#[injectable]
impl Broken {
    /// Always fails.
    fn new() -> Result<Self> {
        Err(InternalServerErrorException::new("no database").into())
    }
}

/// Module that cannot be created.
#[module(providers = [Broken])]
struct BrokenModule;

/// Root of a module that works and one that does not.
#[module(imports = [A, BrokenModule], providers = [Created<'R'>])]
struct BrokenRoot;

/// M3: creation stops at the first error, which names the module. Modules created before are dropped and no
/// lifecycle hook runs.
#[tokio::test]
async fn m3_a_failed_creation_macro() {
    let error = launch_error::<BrokenRoot>().await;
    assert_eq!(error, ("BrokenModule", "no database".to_owned()));
    assert_eq!(take_journal(), ["create Shared", "drop Shared"]);
}

/// Creates and initializes an application. The journal holds the events of `init`.
async fn initialized<M: Module>() -> App<M, AxumAdapter> {
    let mut app = launch::<M>().await;
    start_journal();
    app.init().await.unwrap();
    app
}

/// L1: modules initialize from the farthest to the root, and init completes before bootstrap starts.
#[tokio::test]
async fn l1_a_init_order_macro() {
    let _app = initialized::<Chain>().await;
    assert_eq!(take_journal(), phases(&["C", "A", "B", "R"], &INIT));
}

/// L1: the longest import path decides, so C runs before A although the root also imports C directly.
#[tokio::test]
async fn l1_b_longest_path_macro() {
    let _app = initialized::<LongestPath>().await;
    assert_eq!(take_journal(), phases(&["C", "A", "R"], &INIT));
}

/// L2: each shutdown phase completes for all modules before the next, in reverse init order.
#[tokio::test]
async fn l2_a_shutdown_order_macro() {
    let mut app = initialized::<Chain>().await;
    start_journal();
    app.close().await.unwrap();
    assert_eq!(take_journal(), phases(&["R", "B", "A", "C"], &SHUTDOWN));
}

/// Provider whose first hook fails.
#[injectable]
struct FailingInit;

impl OnModuleInit for FailingInit {
    /// Always fails.
    async fn on_module_init(&self) -> Result<()> {
        record("F on_module_init");
        Err(InternalServerErrorException::new("no connection").into())
    }
}

/// Module between B and the root.
#[module(providers = [FailingInit])]
struct FailingModule;

/// Root of a module that initializes and one that does not.
#[module(imports = [B, FailingModule])]
struct FailingRoot;

journal_hooks!(FailingRoot => "R");

/// Creates an application whose second init hook fails. Returns the error of `init`.
async fn failed_init() -> (App<FailingRoot, AxumAdapter>, AppError) {
    let mut app = launch::<FailingRoot>().await;
    let error = app.init().await.unwrap_err();
    (app, error)
}

/// L4: after a failing init hook, no other init or bootstrap hook runs.
#[tokio::test]
async fn l4_a_failing_init_hook_macro() {
    let (_app, error) = failed_init().await;
    assert!(
        matches!(&error, AppError::Hook { hook: "on_module_init", source, .. }
            if source.to_string() == "no connection"),
        "{error:?}"
    );
    assert_eq!(take_journal(), ["B on_module_init", "F on_module_init"]);
}

/// L4: `close` after a failed init runs the shutdown hooks of every module.
#[tokio::test]
async fn l4_b_close_after_failed_init_macro() {
    let (mut app, _) = failed_init().await;
    start_journal();
    app.close().await.unwrap();
    assert_eq!(take_journal(), phases(&["R", "B"], &SHUTDOWN));
}

/// F1: an application context is already initialized and gives access to exported providers.
#[tokio::test]
async fn f1_a_application_context_macro() {
    /// Provider with a hook.
    #[injectable]
    struct Hooked;
    journal_hooks!(Hooked => "P");

    /// Exports the provider.
    #[module(providers = [Hooked], exports = [Hooked])]
    struct HookedModule;

    start_journal();
    let context = Factory::create_application_context::<HookedModule>().await;
    let _: Arc<Hooked> = context.unwrap().get();
    assert_eq!(take_journal(), phases(&["P"], &INIT));
}
