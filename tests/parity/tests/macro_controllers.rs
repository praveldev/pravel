//! Macro controllers: rules K1 to K17, as far as `crates/macros/tests/controller.rs` does not cover them.
//!
//! NestJS sources (nestjs/nest, version 12.7.4): `packages/core/injector/module.ts` (`addInjectable`: one instance per
//! class and module), `packages/core/guards/guards-context-creator.ts` (`getInstanceByMetatype` looks in the
//! injectables of the module), `packages/core/helpers/context-creator.ts` (levels are concatenated, not deduplicated).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{cell::Cell, marker::PhantomData, sync::Arc};

use pravel::prelude::*;
use pravel_parity::*;

/// Defines a controller whose four routes have the same receiver and differ in the return type.
macro_rules! forms {
    ($controller:ident, $path:literal, ($($receiver:tt)*) [$($asyncness:tt)?]) => {
        /// Controller declared by `forms!`.
        #[injectable]
        struct $controller;

        #[controller($path)]
        impl $controller {
            /// Returns a plain value.
            #[get("plain")]
            $($asyncness)? fn plain($($receiver)*) -> u8 {
                1
            }

            /// Returns a `Result`.
            #[get("result")]
            $($asyncness)? fn result($($receiver)*) -> Result<u8> {
                Ok(1)
            }

            /// Returns a reply in a `Result`.
            #[get("result-reply")]
            $($asyncness)? fn result_reply($($receiver)*) -> Result<Reply> {
                Ok(Reply::data(1))
            }

            /// Returns a reply.
            #[get("reply")]
            $($asyncness)? fn reply($($receiver)*) -> Reply {
                Reply::data(1)
            }

            /// Fails.
            #[get("error")]
            $($asyncness)? fn error($($receiver)*) -> Result<u8> {
                Err(ConflictException::new("error").into())
            }
        }
    };
}

forms!(RefSync, "ref-sync", (&self) []);
forms!(RefAsync, "ref-async", (&self) [async]);
forms!(ArcSync, "arc-sync", (self: Arc<Self>) []);
forms!(ArcAsync, "arc-async", (self: Arc<Self>) [async]);

/// Lists the four controllers.
#[module(controllers = [RefSync, RefAsync, ArcSync, ArcAsync])]
struct FormsModule;

/// K3-a: every receiver, sync or async, with every return type, gives the same answer. An error reaches the default
/// filter from each of them.
#[tokio::test]
async fn k3_a_all_forms_of_methods() {
    let router = serve::<FormsModule>().await;
    for class in ["ref-sync", "ref-async", "arc-sync", "arc-async"] {
        for method in ["plain", "result", "result-reply", "reply"] {
            let path = format!("/{class}/{method}");
            let answer = call("GET", path.clone()).send(&router).await;
            assert_eq!(answer.plain(), (200, "1"), "{path}");
        }
        let answer = call("GET", format!("/{class}/error")).send(&router).await;
        assert_eq!(answer.status, 409, "{class}");
    }
}

thread_local! {
    /// Number given to the last [`Numbered`].
    static LAST: Cell<usize> = const { Cell::new(0) };
}

/// Guard and pipe that knows which instance it is.
struct Numbered(usize);

#[injectable]
impl Numbered {
    /// Takes the next number and records the creation.
    fn new() -> Self {
        LAST.set(LAST.get() + 1);
        record(format!("create {}", LAST.get()));
        Self(LAST.get())
    }
}

impl CanActivate for Numbered {
    /// Records the number and allows the request.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        record(format!("guard {}", self.0));
        Ok(true)
    }
}

/// Other name of the guard.
type Alias = Numbered;

/// Path of a generic controller.
trait Resource: Send + Sync + 'static {
    /// Path of the controller.
    const PATH: &'static str;
}

/// First path.
struct Cats;

impl Resource for Cats {
    const PATH: &'static str = "cats";
}

/// Second path.
struct Dogs;

impl Resource for Dogs {
    const PATH: &'static str = "dogs";
}

/// Controller guarded by [`Numbered`].
struct Guarded<R>(PhantomData<R>);

#[controller(R::PATH)]
#[use_guards(Numbered)]
impl<R: Resource> Guarded<R> {
    /// Creates the controller.
    fn new() -> Self {
        Self(PhantomData)
    }

    /// Guarded by the controller only.
    #[get]
    fn index(&self) {}

    /// Guarded twice by the same class, under two names.
    #[get("twice")]
    #[use_guards(Alias)]
    fn twice(&self) {}
}

/// Forgets the numbers and creates the application. The journal holds the events of its creation.
async fn numbered<M: Module>() -> App<M, AxumAdapter> {
    LAST.set(0);
    launch::<M>().await
}

/// K9-a: two controllers of a module share one instance of a guard; the one in `providers` is another.
#[tokio::test]
async fn k9_a_one_instance_per_module() {
    /// Has the guard in three places.
    #[module(
        controllers = [Guarded<Cats>, Guarded<Dogs>],
        providers = [Numbered],
        exports = [Numbered],
    )]
    struct SharedModule;

    let mut app = numbered::<SharedModule>().await;
    assert_eq!(app.get::<Numbered>().0, 1);
    let router = start(&mut app).await;
    call("GET", "/cats").send(&router).await;
    call("GET", "/dogs").send(&router).await;
    let expected = ["create 1", "create 2", "guard 2", "guard 2"];
    assert_eq!(take_journal(), expected);
}

/// First module with the guard.
#[module(controllers = [Guarded<Cats>])]
struct CatsModule;

/// Second module with the guard.
#[module(controllers = [Guarded<Dogs>])]
struct DogsModule;

/// Imports both.
#[module(imports = [CatsModule, DogsModule])]
struct ZooModule;

/// K9-b: two modules using the same guard class have an instance each.
#[tokio::test]
async fn k9_b_one_instance_for_each_module() {
    let mut app = numbered::<ZooModule>().await;
    let router = start(&mut app).await;
    call("GET", "/cats").send(&router).await;
    call("GET", "/dogs").send(&router).await;
    let expected = ["create 1", "create 2", "guard 1", "guard 2"];
    assert_eq!(take_journal(), expected);
}

/// K9-e: a class named under an alias is the same class: one instance, which still runs once per level.
#[tokio::test]
async fn k9_e_alias_and_repeated_class() {
    let mut app = numbered::<CatsModule>().await;
    let router = start(&mut app).await;
    call("GET", "/cats/twice").send(&router).await;
    assert_eq!(take_journal(), ["create 1", "guard 1", "guard 1"]);
}

/// Service exported by a module.
#[injectable]
struct Limits;

impl Limits {
    /// Returns the largest number accepted.
    fn largest(&self) -> i64 {
        10
    }
}

/// Owns [`Limits`].
#[module(providers = [Limits], exports = [Limits])]
struct LimitsModule;

/// Guard and pipe with an imported dependency.
struct LimitPolicy(Arc<Limits>);

#[injectable]
impl LimitPolicy {
    /// Keeps the limits.
    fn new(limits: Arc<Limits>) -> Self {
        Self(limits)
    }
}

impl CanActivate for LimitPolicy {
    /// Records the limit and allows the request.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        record(format!("limit {}", self.0.largest()));
        Ok(true)
    }
}

impl PipeTransform<i64> for LimitPolicy {
    type Output = i64;

    /// Returns the number. Fails with 400 when it is too large.
    async fn transform(&self, value: i64, _: &ArgumentMetadata) -> Result<i64> {
        if value > self.0.largest() {
            return Err(BadRequestException::new("too large").into());
        }
        Ok(value)
    }
}

/// Uses [`LimitPolicy`] as a guard and as a pipe.
#[injectable]
struct LimitedController;

#[controller("limited")]
impl LimitedController {
    /// Guarded by the policy.
    #[get]
    #[use_guards(LimitPolicy)]
    fn guarded(&self) {}

    /// Checked by the policy after the conversion to a number.
    #[get(":id")]
    fn checked(&self, #[param("id", ParseIntPipe, LimitPolicy)] id: i64) -> String {
        id.to_string()
    }
}

/// Serves [`LimitedController`].
#[module(imports = [LimitsModule], controllers = [LimitedController])]
struct LimitedModule;

/// K9-c: a guard class receives a provider that its module only imports.
#[tokio::test]
async fn k9_c_guard_with_imported_dependency() {
    let router = serve::<LimitedModule>().await;
    call("GET", "/limited").send(&router).await;
    assert_eq!(take_journal(), ["limit 10"]);
}

/// K9-d: a pipe class on a parameter receives its dependency.
#[tokio::test]
async fn k9_d_pipe_with_dependency() {
    let router = serve::<LimitedModule>().await;
    let small = call("GET", "/limited/10").send(&router).await;
    assert_eq!(small.plain(), (200, "10"));
    let large = call("GET", "/limited/11").send(&router).await;
    assert_eq!(large.status, 400);
}

/// Name of the module that owns a controller.
struct Owner(&'static str);

/// Controller listed by two modules, with a provider of each.
struct OwnedController<R> {
    owner: Arc<Owner>,
    resource: PhantomData<R>,
}

#[controller(R::PATH)]
impl<R: Resource> OwnedController<R> {
    /// Creates the controller.
    fn new(owner: Arc<Owner>) -> Self {
        let resource = PhantomData;
        Self { owner, resource }
    }

    /// Returns the name of the owner.
    #[get("owner")]
    fn owner(&self) -> &'static str {
        self.owner.0
    }
}

/// K5-b: a controller takes its providers from the module that lists it, also when several modules list it.
#[tokio::test]
async fn k5_b_controllers_in_several_modules() {
    /// First owner.
    #[module(
        controllers = [OwnedController<Cats>],
        providers = [{ provide: Owner, use_value: Owner("cats module") }],
    )]
    struct FirstModule;

    /// Second owner, which imports the first.
    #[module(
        imports = [FirstModule],
        controllers = [OwnedController<Dogs>],
        providers = [{ provide: Owner, use_value: Owner("dogs module") }],
    )]
    struct SecondModule;

    let router = serve::<SecondModule>().await;
    for (path, owner) in [
        ("/cats/owner", "cats module"),
        ("/dogs/owner", "dogs module"),
    ] {
        let answer = call("GET", path).send(&router).await;
        assert_eq!(answer.plain(), (200, owner));
    }
}

/// K5-c and R3: one concrete controller listed by two modules declares its routes twice, which is an error at startup.
/// Known difference: NestJS registers both, and the first one answers.
#[tokio::test]
async fn k5_c_same_controller_in_two_modules() {
    /// Lists the controller of [`CatsModule`] again.
    #[module(imports = [CatsModule], controllers = [Guarded<Cats>])]
    struct AgainModule;

    let result = launch::<AgainModule>().await.init().await;
    assert!(
        matches!(&result, Err(AppError::DuplicateRoute { path, .. }) if path == "/cats"),
        "{result:?}"
    );
}

/// Guard that records its creation and allows every request.
struct Conditional;

#[injectable]
impl Conditional {
    /// Records the creation.
    fn new() -> Self {
        record("create Conditional");
        Self
    }
}

impl CanActivate for Conditional {
    /// Allows every request.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

/// Controller with conditional routes at every position.
#[injectable]
struct ConditionalController;

#[controller]
impl ConditionalController {
    /// Left out, first in the block.
    #[cfg(any())]
    #[get("first")]
    fn first(&self) -> Missing {}

    /// Variant that is left out.
    #[cfg(not(test))]
    #[get("variant")]
    fn variant(&self) -> u8 {
        1
    }

    /// Variant that is compiled.
    #[cfg(test)]
    #[get("variant")]
    fn variant(&self) -> u8 {
        2
    }

    /// Always there.
    #[get("always")]
    fn always(&self) {}

    /// Left out, last in the block.
    #[cfg(any())]
    #[get("last")]
    #[use_guards(Conditional)]
    fn last(&self) {}
}

/// Serves [`ConditionalController`].
#[module(controllers = [ConditionalController])]
struct ConditionalModule;

/// K17-b: routes under `#[cfg]` are declared exactly when their method is compiled, at every position and with two
/// variants of one method.
#[tokio::test]
async fn k17_b_conditional_routes() {
    let mut app = launch::<ConditionalModule>().await;
    let router = start(&mut app).await;
    let paths: Vec<_> = app.routes().unwrap().iter().map(|one| one.path()).collect();
    assert_eq!(paths, ["/variant", "/always"]);
    let answer = call("GET", "/variant").send(&router).await;
    assert_eq!(answer.plain(), (200, "2"));
}

/// K17-c: the module still creates the enhancer class of a route that is left out (section 4.4 of the spec). A
/// hand-written controller would not have it.
#[tokio::test]
async fn k17_c_enhancer_of_a_missing_route() {
    launch::<ConditionalModule>().await;
    assert_eq!(take_journal(), ["create Conditional"]);
}

/// Provider with a number.
struct Counter(u8);

#[injectable]
impl Counter {
    /// Creates the provider.
    fn new() -> Self {
        Self(7)
    }
}

/// Returns the body of `GET <path>` in the application of `M`.
async fn body_of<M: Module>(path: &str) -> String {
    let router = serve::<M>().await;
    let answer = call("GET", path).send(&router).await;
    assert_eq!(answer.status.as_u16(), 200, "{path}: {}", answer.text());
    answer.text().to_owned()
}

/// K1-a: a controller without fields and without `new` needs `#[injectable]` on the struct, and is served.
#[tokio::test]
async fn k1_a_controller_without_fields() {
    /// Has neither fields nor `new`.
    #[injectable]
    struct Bare;

    #[controller("bare")]
    impl Bare {
        /// Returns a number.
        #[get]
        fn index(&self) -> u8 {
            1
        }
    }

    /// Serves the controller.
    #[module(controllers = [Bare])]
    struct BareModule;

    assert_eq!(body_of::<BareModule>("/bare").await, "1");
}

/// K1-b: the dependencies of a controller are its fields, also in a generic one, or the parameters of the `new` in its
/// `#[controller]` block.
#[tokio::test]
async fn k1_b_controllers_with_fields() {
    /// Fields are injected.
    #[injectable]
    struct Plain {
        counter: Arc<Counter>,
    }

    #[controller("plain")]
    impl Plain {
        /// Returns the number of the provider.
        #[get]
        fn index(&self) -> u8 {
            self.counter.0
        }
    }

    /// Generic, with injected fields.
    #[injectable]
    struct Generic<T: Send + Sync + 'static> {
        value: Arc<T>,
        counter: Arc<Counter>,
    }

    #[controller("generic")]
    impl<T: Clone + Into<u16> + Send + Sync + 'static> Generic<T> {
        /// Adds both values.
        #[get]
        fn index(&self) -> u16 {
            let value: u16 = (*self.value).clone().into();
            value + u16::from(self.counter.0)
        }
    }

    /// Created by `new`, because a field is not a dependency.
    struct WithNew {
        counter: Arc<Counter>,
        step: u8,
    }

    #[controller("new")]
    impl WithNew {
        /// Creates the controller.
        fn new(counter: Arc<Counter>) -> Self {
            Self { counter, step: 2 }
        }

        /// Adds the step.
        #[get]
        fn index(&self) -> u8 {
            self.counter.0 + self.step
        }
    }

    /// Serves the three controllers.
    #[module(
        controllers = [Plain, Generic<u8>, WithNew],
        providers = [Counter, { provide: u8, use_value: 100 }],
    )]
    struct FieldsModule;

    assert_eq!(body_of::<FieldsModule>("/plain").await, "7");
    assert_eq!(body_of::<FieldsModule>("/generic").await, "107");
    assert_eq!(body_of::<FieldsModule>("/new").await, "9");
}

/// K1-c: a `new` in a second block that carries `#[injectable]` creates the controller.
#[tokio::test]
async fn k1_c_new_in_another_block() {
    /// Its routes and its constructor are in different blocks.
    struct Split(u8);

    #[controller("split")]
    impl Split {
        /// Returns the field.
        #[get]
        fn index(&self) -> u8 {
            self.0
        }
    }

    #[injectable]
    impl Split {
        /// Records its call.
        fn new(counter: Arc<Counter>) -> Self {
            record("Split::new");
            Self(counter.0 + 1)
        }
    }

    /// Serves the controller.
    #[module(controllers = [Split], providers = [Counter])]
    struct SplitModule;

    launch::<SplitModule>().await;
    assert_eq!(take_journal(), ["Split::new"]);
    assert_eq!(body_of::<SplitModule>("/split").await, "8");
}

/// K1-d: a hand-written module may create a macro controller that is not `Injectable`.
#[tokio::test]
async fn k1_d_controller_created_by_hand() {
    /// Nothing tells pravel how to create it.
    struct Manual {
        number: u8,
    }

    #[controller("manual")]
    impl Manual {
        /// Returns the field.
        #[get]
        fn index(&self) -> u8 {
            self.number
        }
    }

    /// Creates the controller itself.
    struct ManualModule {
        controller: Arc<Manual>,
    }

    impl Module for ManualModule {
        type Imports = ();

        /// Creates the controller. Never fails.
        async fn create((): Self::Imports) -> Result<Self> {
            let controller = Arc::new(Manual { number: 3 });
            Ok(Self { controller })
        }

        /// Registers the controller.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            module.controller(&self.controller, ());
        }
    }

    assert_eq!(body_of::<ManualModule>("/manual").await, "3");
}

/// Name that an enhancer records.
#[derive(Clone)]
struct Label(&'static str);

/// Guard, interceptor, pipe and filter whose only field is injected.
#[injectable]
struct FieldEnhancer<const N: u8> {
    label: Arc<Label>,
}

impl<const N: u8> CanActivate for FieldEnhancer<N> {
    /// Records the guard and allows the request.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        record(format!("guard {}{N}", self.label.0));
        Ok(true)
    }
}

impl<const N: u8> Interceptor for FieldEnhancer<N> {
    /// Records both sides of the handler. Fails when it fails.
    async fn intercept(&self, _: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        record(format!("before {}{N}", self.label.0));
        let reply = next.handle().await;
        record(format!("after {}{N}", self.label.0));
        reply
    }
}

impl<const N: u8> PipeTransform for FieldEnhancer<N> {
    type Output = Value;

    /// Records the pipe and returns the value.
    async fn transform(&self, value: Value, _: &ArgumentMetadata) -> Result<Value> {
        record(format!("pipe {}{N}", self.label.0));
        Ok(value)
    }
}

impl<const N: u8> ExceptionFilter for FieldEnhancer<N> {
    type Exception = Exception;

    /// Records the filter and answers with a value.
    async fn catch(&self, _: &Exception, _: &ArgumentsHost) -> Result<Reply> {
        record(format!("filter {}{N}", self.label.0));
        Ok(Reply::data("caught"))
    }
}

/// K8-c: enhancer classes whose fields are injected work as global components, on a controller, on a route and on a
/// parameter, in the usual order.
#[tokio::test]
async fn k8_c_enhancers_with_injected_fields() {
    /// Its route fails after the pipes.
    #[injectable]
    struct Enhanced;

    #[controller("enhanced")]
    #[use_guards(FieldEnhancer<2>)]
    #[use_interceptors(FieldEnhancer<2>)]
    #[use_pipes(FieldEnhancer<2>)]
    #[use_filters(FieldEnhancer<2>)]
    impl Enhanced {
        /// Records its call and fails.
        #[get(":id")]
        #[use_guards(FieldEnhancer<3>)]
        fn index(&self, #[param("id", FieldEnhancer<4>)] _id: Value) -> Result<u8> {
            record("handler");
            Err(ConflictException::new("no").into())
        }
    }

    /// Registers the global components.
    #[module(
        controllers = [Enhanced],
        providers = [
            { provide: APP_GUARD, use_class: FieldEnhancer<1> },
            { provide: APP_INTERCEPTOR, use_class: FieldEnhancer<1> },
            { provide: APP_PIPE, use_class: FieldEnhancer<1> },
            { provide: APP_FILTER, use_class: FieldEnhancer<1> },
            { provide: Label, use_value: Label("L") },
        ],
    )]
    struct EnhancedModule;

    let router = serve::<EnhancedModule>().await;
    let answer = call("GET", "/enhanced/5").send(&router).await;
    assert_eq!(answer.text(), "caught");
    let expected = [
        "guard L1",
        "guard L2",
        "guard L3",
        "before L1",
        "before L2",
        "pipe L1",
        "pipe L2",
        "pipe L4",
        "handler",
        "after L2",
        "after L1",
        "filter L2",
    ];
    assert_eq!(take_journal(), expected);
}
