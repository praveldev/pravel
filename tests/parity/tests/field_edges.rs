//! Edge cases of field injection (`#[injectable]` on a struct, W4): unit and tuple structs, generics, trait objects,
//! `Reflector`, hooks of enhancers that only a route names, and an imported dependency of a controller.
//!
//! The orders follow `pipeline.rs` and `lifecycle.rs`, where the NestJS sources are listed. NestJS creates a class with
//! and without a constructor in the same way (`packages/core/injector/injector.ts`, `new metatype(...instances)`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::atomic::{AtomicU32, Ordering};

use pravel::prelude::*;
use pravel_parity::*;

/// Names the roles that a route accepts.
static ROLE: MetadataKey<String> = MetadataKey::new("role");

/// Decides whether a role may pass.
trait Policy: Send + Sync {
    /// Returns whether the role may pass.
    fn allows(&self, role: &str) -> bool;
}

/// Lets only `admin` pass.
#[injectable]
struct Strict;

impl Policy for Strict {
    /// Allows `admin` only.
    fn allows(&self, role: &str) -> bool {
        role == "admin"
    }
}

/// Guard with a `Reflector` and a trait object, in this order, and a second field of the same type as the first.
#[injectable]
struct RoleGuard {
    reflector: Reflector,
    policy: Arc<dyn Policy>,
    again: Reflector,
}

impl CanActivate for RoleGuard {
    /// Allows the request when the route names no role or its role passes the policy.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        let first = self
            .reflector
            .get_all_and_override(&ROLE, &[ctx.get_handler(), ctx.get_class()]);
        let second = self
            .again
            .get_all_and_override(&ROLE, &[ctx.get_handler(), ctx.get_class()]);
        assert_eq!(first, second);
        Ok(first.is_none_or(|role| self.policy.allows(role)))
    }
}

/// Controller whose routes carry a role.
#[injectable]
struct Vault;

#[controller("vault")]
#[use_guards(RoleGuard)]
impl Vault {
    /// Needs `admin`.
    #[get("safe")]
    #[set_metadata(ROLE, "admin".to_owned())]
    fn safe(&self) -> &'static str {
        "safe"
    }

    /// Needs `guest`, which the policy refuses.
    #[get("lobby")]
    #[set_metadata(ROLE, "guest".to_owned())]
    fn lobby(&self) -> &'static str {
        "lobby"
    }

    /// Needs nothing.
    #[get("open")]
    fn open(&self) -> &'static str {
        "open"
    }
}

/// Root of the vault.
#[module(controllers = [Vault], providers = [{ provide: dyn Policy, use_class: Strict }])]
struct VaultModule;

/// P2: a guard whose fields are a `Reflector` (twice) and an `Arc<dyn Trait>` reads the metadata of the route and
/// consults the policy.
#[tokio::test]
async fn p2_b_guard_with_reflector_and_trait_object() {
    let router = serve::<VaultModule>().await;
    assert_eq!(
        call("GET", "/vault/safe").send(&router).await.plain().0,
        200
    );
    assert_eq!(
        call("GET", "/vault/lobby").send(&router).await.plain().0,
        403
    );
    assert_eq!(
        call("GET", "/vault/open").send(&router).await.plain(),
        (200, "open")
    );
}

/// Store of one kind of item. Generic.
#[injectable]
struct Shelf<T: Send + Sync + 'static> {
    items: Arc<Items<T>>,
}

/// Contents of a shelf, created by a constructor.
struct Items<T: Send + Sync + 'static> {
    marker: std::marker::PhantomData<fn() -> T>,
}

#[injectable]
impl<T: Send + Sync + 'static> Items<T> {
    /// Creates empty contents.
    fn new() -> Self {
        Self {
            marker: std::marker::PhantomData,
        }
    }
}

/// Kind of item.
struct Cat;

/// Kind of item.
struct Dog;

/// Guard that records the type name of its shelf and allows the request.
#[injectable]
struct ShelfGuard<T: Send + Sync + 'static> {
    shelf: Arc<Shelf<T>>,
}

impl<T: Send + Sync + 'static> CanActivate for ShelfGuard<T> {
    /// Records the guard with the type of its items.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        let _ = &self.shelf.items.marker;
        record(format!(
            "guard {}",
            std::any::type_name::<T>().rsplit("::").next().unwrap()
        ));
        Ok(true)
    }
}

/// Controller with a generic guard, listed for two types.
#[injectable]
struct Pets<T: Send + Sync + 'static> {
    shelf: Arc<Shelf<T>>,
}

#[controller("pets")]
#[use_guards(ShelfGuard<T>)]
impl<T: Send + Sync + 'static> Pets<T> {
    /// Returns the number of references to the shelf.
    #[get]
    fn count(&self) -> String {
        let _ = &self.shelf;
        std::any::type_name::<T>()
            .rsplit("::")
            .next()
            .unwrap()
            .to_owned()
    }
}

/// Lists the generic classes for two types. Both controllers have the same path, so only one is mounted per module.
#[module(controllers = [Pets<Cat>], providers = [Items<Cat>, Shelf<Cat>, Items<Dog>, Shelf<Dog>])]
struct CatPets;

/// Lists the generic classes for the second type.
#[module(controllers = [Pets<Dog>], providers = [Items<Dog>, Shelf<Dog>, Items<Cat>, Shelf<Cat>])]
struct DogPets;

/// P1: a generic field-injected guard of a generic controller is created for the type of its controller.
#[tokio::test]
async fn p1_f_generic_guard_follows_its_controller() {
    let cats = serve::<CatPets>().await;
    assert_eq!(call("GET", "/pets").send(&cats).await.plain(), (200, "Cat"));
    assert_eq!(take_journal(), ["guard Cat"]);
    let dogs = serve::<DogPets>().await;
    assert_eq!(call("GET", "/pets").send(&dogs).await.plain(), (200, "Dog"));
    assert_eq!(take_journal(), ["guard Dog"]);
}

/// Enhancer without fields, as a unit struct.
#[injectable]
struct Unit;

/// Enhancer without fields, with braces.
#[injectable]
struct Braced {}

/// Enhancer without fields, as a tuple struct.
#[injectable]
struct Empty();

/// Implements the four enhancer traits for classes without fields. Each records `<kind> <name>`.
macro_rules! recording_enhancers {
    ($($class:ident),+) => {$(
        impl CanActivate for $class {
            /// Records the guard and allows the request.
            async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
                record(concat!("guard ", stringify!($class)));
                Ok(true)
            }
        }
        impl Interceptor for $class {
            /// Records the two parts around the inner steps.
            async fn intercept(&self, _: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
                record(concat!("before ", stringify!($class)));
                let reply = next.handle().await;
                record(concat!("after ", stringify!($class)));
                reply
            }
        }
        impl PipeTransform for $class {
            type Output = Value;

            /// Records the pipe and returns the value unchanged.
            async fn transform(&self, value: Value, _: &ArgumentMetadata) -> Result<Value> {
                record(concat!("pipe ", stringify!($class)));
                Ok(value)
            }
        }
        impl ExceptionFilter for $class {
            type Exception = Exception;

            /// Records the filter and answers with its name.
            async fn catch(&self, _: &Exception, _: &ArgumentsHost) -> Result<Reply> {
                record(concat!("filter ", stringify!($class)));
                Ok(Reply::data(stringify!($class)))
            }
        }
    )+};
}

recording_enhancers!(Unit, Braced, Empty);

/// Controller whose enhancers have no fields.
#[injectable]
struct Bare;

#[controller("bare")]
#[use_guards(Unit, Braced)]
#[use_interceptors(Unit, Empty)]
#[use_pipes(Braced)]
#[use_filters(Unit, Empty)]
impl Bare {
    /// Succeeds.
    #[get("ok/:id")]
    #[use_guards(Empty)]
    fn ok(&self, #[param("id", Unit)] id: Value) -> Value {
        record("handler");
        id
    }

    /// Fails.
    #[get("fail")]
    fn fail(&self) -> Result<()> {
        Err(NotFoundException::default().into())
    }
}

/// Root of the bare classes.
#[module(controllers = [Bare])]
struct BareModule;

/// P1: enhancers without fields (unit, braced and tuple structs) run in declaration order at every level.
#[tokio::test]
async fn p1_g_enhancers_without_fields() {
    let router = serve::<BareModule>().await;
    assert_eq!(
        call("GET", "/bare/ok/3").send(&router).await.plain(),
        (200, "3")
    );
    let expected = [
        "guard Unit",
        "guard Braced",
        "guard Empty",
        "before Unit",
        "before Empty",
        "pipe Braced",
        "pipe Unit",
        "handler",
        "after Empty",
        "after Unit",
    ];
    assert_eq!(take_journal(), expected);
}

/// P1 and P7: of the filters `Unit, Empty` the last declared runs alone; its reply takes the status of the exception.
#[tokio::test]
async fn p1_h_last_filter_without_fields_runs() {
    let router = serve::<BareModule>().await;
    assert_eq!(
        call("GET", "/bare/fail").send(&router).await.plain(),
        (404, "Empty")
    );
    let expected = [
        "guard Unit",
        "guard Braced",
        "before Unit",
        "before Empty",
        "after Empty",
        "after Unit",
        "filter Empty",
    ];
    assert_eq!(take_journal(), expected);
}

/// Guard with a field and hooks, which only the routes name: it is not in any `providers` list.
#[injectable]
struct HookedGuard {
    #[allow(dead_code)]
    policy: Arc<dyn Policy>,
}

impl CanActivate for HookedGuard {
    /// Allows every request.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

journal_hooks!(HookedGuard => "HookedGuard");

/// First controller that names the guard.
#[injectable]
struct First;

#[controller("first")]
#[use_guards(HookedGuard)]
impl First {
    /// Succeeds.
    #[get]
    fn index(&self) -> &'static str {
        "first"
    }
}

/// Second controller that names the guard, at route level.
#[injectable]
struct Second;

#[controller("second")]
impl Second {
    /// Succeeds.
    #[get]
    #[use_guards(HookedGuard)]
    fn index(&self) -> &'static str {
        "second"
    }
}

/// Root of the hooked guard.
#[module(controllers = [First, Second], providers = [{ provide: dyn Policy, use_class: Strict }])]
struct HookedModule;

/// H1: the hooks of a field-injected guard that only routes name run once, though two controllers use it.
#[tokio::test]
async fn h1_i_hooks_of_a_guard_named_only_by_routes() {
    let mut app = launch::<HookedModule>().await;
    app.init().await.unwrap();
    let expected = [
        "HookedGuard on_module_init",
        "HookedGuard on_application_bootstrap",
    ];
    let events = take_journal();
    assert_eq!(
        events
            .iter()
            .filter(|e| e.starts_with("HookedGuard"))
            .cloned()
            .collect::<Vec<_>>(),
        expected
    );
    app.close().await.unwrap();
    let closing: Vec<_> = take_journal()
        .into_iter()
        .filter(|e| e.starts_with("HookedGuard"))
        .collect();
    assert_eq!(
        closing,
        [
            "HookedGuard on_module_destroy",
            "HookedGuard before_application_shutdown",
            "HookedGuard on_application_shutdown"
        ]
    );
}

/// Counter that survives requests, created by a constructor.
struct Hits(AtomicU32);

#[injectable]
impl Hits {
    /// Creates a counter at zero.
    fn new() -> Self {
        Self(AtomicU32::new(0))
    }
}

/// Controller that counts through a field.
#[injectable]
struct Counter {
    hits: Arc<Hits>,
}

#[controller("counter")]
impl Counter {
    /// Returns the number of calls so far.
    #[get]
    fn next(self: Arc<Self>) -> String {
        (self.hits.0.fetch_add(1, Ordering::SeqCst) + 1).to_string()
    }
}

/// Root of the counter.
#[module(controllers = [Counter], providers = [Hits])]
struct CounterModule;

/// P9: the field-injected controller and its dependency are singletons across requests, with `self: Arc<Self>`.
#[tokio::test]
async fn p9_b_controller_instance_is_shared() {
    let router = serve::<CounterModule>().await;
    for expected in ["1", "2", "3"] {
        assert_eq!(
            call("GET", "/counter").send(&router).await.plain(),
            (200, expected)
        );
    }
}

/// Provider of a module that another module imports.
#[injectable]
pub struct Secret;

/// Exports the secret.
#[module(providers = [Secret], exports = [Secret])]
struct SecretModule;

/// Pipe that holds an imported provider and a trait object.
#[injectable]
struct SecretPipe {
    #[allow(dead_code)]
    secret: Arc<Secret>,
}

impl PipeTransform for SecretPipe {
    type Output = Value;

    /// Wraps the value in brackets.
    async fn transform(&self, value: Value, _: &ArgumentMetadata) -> Result<Value> {
        Ok(Value::String(format!(
            "[{}]",
            value.as_str().unwrap_or("?")
        )))
    }
}

/// Controller with an imported dependency and a pipe on a query parameter.
#[injectable]
struct Door {
    #[allow(dead_code)]
    secret: Arc<Secret>,
}

#[controller("door")]
impl Door {
    /// Returns the piped value.
    #[get]
    fn knock(&self, #[query("who", SecretPipe)] who: Value) -> Value {
        who
    }
}

/// Root of the door. It imports the secret.
#[module(imports = [SecretModule], controllers = [Door])]
struct DoorModule;

/// P6: a pipe on a query parameter, with a field from an imported module, transforms the value.
#[tokio::test]
async fn p6_g_query_pipe_with_imported_field() {
    let router = serve::<DoorModule>().await;
    assert_eq!(
        call("GET", "/door?who=me").send(&router).await.plain(),
        (200, "[me]")
    );
}

/// Provider with public items, whose field is written with a full path and a visibility.
#[injectable]
pub struct Visible {
    /// Shared secret, written as a path.
    pub(crate) secret: std::sync::Arc<Secret>,
    /// Same secret, with an attribute on the field.
    #[allow(dead_code)]
    pub other: ::std::sync::Arc<Secret>,
}

/// Root that exposes [`Visible`].
#[module(imports = [SecretModule], providers = [Visible], exports = [Visible])]
struct VisibleModule;

/// W4-a: fields with a visibility, a full `Arc` path and an attribute are injected with the one shared instance.
#[tokio::test]
async fn w4_g_visibility_and_paths_in_fields() {
    let app = launch::<VisibleModule>().await;
    let visible = app.get::<Visible>();
    assert!(Arc::ptr_eq(&visible.secret, &visible.other));
}
