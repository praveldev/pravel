//! `fn constructor(..);` and functions without `&self`, compiled and run.

#![deny(warnings, missing_docs)]
// Clippy allows `unwrap` in test functions only.
#![allow(clippy::unwrap_used)]

mod common;

use std::marker::PhantomData;

use common::{get, request, send, service};
use pravel::{DeserializePipe, prelude::*};
use serde::{Deserialize, de::DeserializeOwned};

/// The services, in a module of their own as in another file.
mod auth {
    use std::fmt::{self, Write};

    use super::*;

    /// Tells the time.
    pub trait Clock: Send + Sync + 'static {
        /// Returns the hour.
        fn hour(&self) -> u8;
    }

    /// Clock that stands still.
    #[injectable]
    pub struct Noon;

    impl Clock for Noon {
        /// Returns 12.
        fn hour(&self) -> u8 {
            12
        }
    }

    /// Without dependencies.
    #[injectable]
    impl Users {
        fn constructor();

        /// Is a value in itself.
        pub fn name(id: i64) -> String {
            format!("user{id}")
        }
    }

    /// Login.
    #[injectable]
    impl AuthService {
        /// Every kind of dependency.
        fn constructor(
            /// Tells the time.
            clock: dyn Clock,
            // The long form.
            users: Arc<Users>,
            reflector: Reflector,
            #[allow(dead_code)] unused: Noon,
        );

        /// CT-R17: the field is an `Arc`, which can be cloned and moved into a task.
        pub fn share() -> (Arc<dyn Clock>, Arc<Users>) {
            (self.clock.clone(), Arc::clone(&self.users))
        }

        /// Uses `self` in a macro call only.
        pub fn describe() -> String {
            format!("{} at {}", Self::hash("a"), self.clock.hour())
        }

        /// Does not use `self`, only the module `fmt`.
        pub fn hash(text: &str) -> String {
            use std::fmt::{self as format, Write as _};
            /// Has its own `self`.
            struct Nested(usize);
            impl Nested {
                /// Returns the number.
                fn get(&self) -> usize {
                    self.0
                }
            }
            let mut output = String::new();
            let done: format::Result = write!(output, "#{}", Nested(text.len()).get());
            done.map(|()| output).unwrap_or_default()
        }

        /// Borrows from `self`, although `prefix` is a reference too.
        pub fn borrowed(prefix: &str) -> &Users {
            let _ = prefix;
            &self.users
        }

        /// Uses `self` in an `async` block and a closure.
        pub async fn find<T: Into<i64>>(id: T) -> Option<String> {
            let id = id.into();
            async { Some(id).map(|_| self.clock.hour().to_string()) }.await
        }

        /// Has a receiver of its own.
        pub fn shared(self: Arc<Self>) -> usize {
            Arc::strong_count(&self.users)
        }

        /// Is `const`.
        pub const fn reflector() -> &Reflector {
            &self.reflector
        }
    }

    /// CT2-c: another block reads the fields, with the receiver written.
    impl AuthService {
        /// Writes the hour.
        pub fn write(&self, output: &mut String) -> fmt::Result {
            write!(output, "{}", self.clock.hour())
        }
    }

    /// CT2-c: so does a child module.
    mod child {
        /// Returns the hour.
        pub fn hour(service: &super::AuthService) -> u8 {
            service.clock.hour()
        }
    }
    pub use child::hour;

    /// CT2-b: private dependency.
    #[injectable]
    struct Secret;

    /// CT2-b: private class.
    #[injectable]
    impl Hidden {
        pub(self) fn constructor(secret: Secret);

        /// Uses the dependency.
        fn works() -> bool {
            Arc::strong_count(&self.secret) > 0
        }
    }

    /// CT2-b: class of the crate, which uses the private one.
    #[injectable]
    impl Visible {
        pub(crate) fn constructor(service: AuthService);

        /// Uses the dependency.
        pub(crate) fn hour() -> u8 {
            hour(&self.service)
        }
    }

    /// CT6: class with a hook and a trait of the user.
    #[injectable]
    impl Startup {
        pub(self) fn constructor(hidden: Hidden, visible: Visible, log: Log);
    }

    impl OnModuleInit for Startup {
        /// Records that it ran.
        async fn on_module_init(&self) -> Result<()> {
            let is_ready = self.hidden.works() && self.visible.hour() == 12;
            let message = if is_ready { "init" } else { "" };
            self.log.0.lock().unwrap().push(message);
            Ok(())
        }
    }

    /// Provides everything.
    #[module(
        providers = [
            Users, Noon, { provide: dyn Clock, use_class: Noon }, AuthService, Secret, Hidden, Visible, Startup,
            { provide: Log, use_value: Log::default() },
        ],
        exports = [AuthService, Log, dyn Clock],
    )]
    pub struct AuthModule;
}

/// What the hooks recorded.
#[derive(Default)]
pub struct Log(std::sync::Mutex<Vec<&'static str>>);

/// CT2-a: re-exported.
pub use auth::{AuthModule, AuthService};

/// CT6: guard with a dependency.
#[injectable]
impl HourGuard {
    fn constructor(clock: dyn auth::Clock);
}

impl CanActivate for HourGuard {
    /// Lets requests with the current hour pass.
    async fn can_activate(&self, ctx: &ExecutionContext) -> Result<bool> {
        let request = ctx.switch_to_http()?.get_request();
        Ok(request.uri().query() == Some(&format!("hour={}", self.clock.hour())))
    }
}

/// What a row can be.
pub trait Row: Send + Sync + 'static {
    /// Name of the table.
    const TABLE: &'static str;
}

/// Row.
pub struct Cat;

impl Row for Cat {
    const TABLE: &'static str = "cats";
}

/// Row.
pub struct Dog;

impl Row for Dog {
    const TABLE: &'static str = "dogs";
}

/// CT4: generic class.
#[injectable]
impl<T: Row> Repository<T>
where
    T: Sized,
{
    fn constructor(service: AuthService, marker: PhantomData<T>);

    /// Returns the table and a value of the dependency.
    pub fn table() -> String {
        format!("{} {}", T::TABLE, self.service.describe())
    }
}

/// CT5-b: one of two blocks.
#[cfg(not(any()))]
#[injectable]
impl Chosen {
    fn constructor();

    /// Tells which one it is.
    pub fn shown(&self) -> &'static str {
        "first"
    }
}

/// CT5-b: the other.
#[cfg(any())]
#[injectable]
impl Chosen {
    fn constructor(missing: Missing);
}

/// Pipe that deserializes and then checks, as an application writes it.
pub struct Valid<T>(DeserializePipe<T>);

impl<T> Valid<T> {
    /// Creates the pipe.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self(DeserializePipe::new())
    }
}

impl<T: DeserializeOwned + Send + 'static> PipeTransform for Valid<T> {
    type Output = T;

    /// Fails with 400 when the value does not fit `T`.
    async fn transform(&self, value: Value, metadata: &ArgumentMetadata) -> Result<T> {
        self.0.transform(value, metadata).await
    }
}

/// Body of a login.
#[derive(Deserialize)]
pub struct CredentialsDto {
    name: String,
}

/// CT1-a, SF1-a: the class under test.
#[controller("auth")]
impl AuthController {
    fn constructor(auth: AuthService, cats: Repository<Cat>, dogs: Repository<Dog>, chosen: Chosen);

    /// Uses `self`.
    #[get]
    async fn index() -> Result<String> {
        let found = self.auth.find(1_i64).await.unwrap_or_default();
        let mut hour = String::new();
        let written = self.auth.write(&mut hour).is_ok();
        let name = self.auth.borrowed("x").name_of();
        let shared = self.auth.clone().shared() > 0;
        let _: &Reflector = self.auth.reflector();
        Ok(format!(
            "{found} {hour} {written} {name} {shared} {}",
            self.chosen.shown()
        ))
    }

    /// Calls helpers.
    #[get("tables")]
    fn tables() -> String {
        Self::join(&self.cats.table(), &self.second())
    }

    /// Does not use `self`.
    #[get("ping/:id")]
    fn ping(id: i64) -> i64 {
        id
    }

    /// The type of the pipe is that of the parameter.
    #[post("login")]
    async fn login(#[body(Valid::new())] dto: CredentialsDto) -> String {
        dto.name
    }

    /// CT6: runs a guard that is created with its dependency.
    #[get("guarded")]
    #[use_guards(HourGuard)]
    fn guarded() -> bool {
        true
    }

    /// CT7: a method with this name is not the constructor.
    #[get("constructor")]
    fn constructor(&self) -> &'static str {
        "route"
    }

    /// Uses `self`.
    fn second() -> String {
        self.dogs.table()
    }

    /// Does not use `self`.
    fn join(first: &str, second: &str) -> String {
        format!("{first}, {second}")
    }
}

impl auth::Users {
    /// Calls an associated function from a method.
    pub fn name_of(&self) -> String {
        Self::name(7)
    }
}

/// SF6: a class written by a macro of the application.
macro_rules! counter {
    ($name:ident, $start:expr) => {
        /// Counts.
        #[injectable]
        impl $name {
            fn constructor(auth: AuthService);

            /// Returns the start and the hour.
            pub fn count() -> String {
                format!("{} {}", $start, self.auth.describe())
            }
        }
    };
}

counter!(Three, 3);

/// SF2-b: `new` next to a method without a receiver.
pub struct Doubled(u32);

#[injectable]
impl Doubled {
    /// Creates the class.
    fn new() -> Self {
        Self(2)
    }

    /// Uses `self`.
    pub fn twice() -> u32 {
        self.0 * 2
    }
}

/// Lists the class of another module.
#[module(
    imports = [AuthModule],
    controllers = [AuthController],
    providers = [Repository<Cat>, Repository<Dog>, Chosen, HourGuard, Three, Doubled],
    exports = [Three, Doubled, HourGuard],
)]
pub struct AppModule;

/// CT1 to CT7, SF1, SF2, SF6: the classes are created with their dependencies, and every method runs.
#[tokio::test]
async fn application() {
    let service = service::<AppModule>().await;
    let ok = |body: &str| (StatusCode::OK, body.to_owned());
    let index = "12 12 true user7 true first";
    assert_eq!(get(&service, "/auth").await, ok(index));
    let tables = "cats #1 at 12, dogs #1 at 12";
    assert_eq!(get(&service, "/auth/tables").await, ok(tables));
    assert_eq!(get(&service, "/auth/ping/5").await, ok("5"));
    assert_eq!(get(&service, "/auth/guarded?hour=12").await, ok("true"));
    let refused = get(&service, "/auth/guarded").await;
    assert_eq!(refused.0, StatusCode::FORBIDDEN);
    assert_eq!(get(&service, "/auth/constructor").await, ok("route"));
}

/// The pipe gets its type from the parameter: `#[body(Valid::new())] dto: CredentialsDto`.
#[tokio::test]
async fn inferred_pipe() {
    let service = service::<AppModule>().await;
    let login = |body| send(&service, request("POST", "/auth/login", body, &[]));
    let (status, _, body) = login(r#"{ "name": "Tom" }"#).await;
    assert_eq!((status, body.as_str()), (StatusCode::CREATED, "Tom"));
    assert_eq!(login("{}").await.0, StatusCode::BAD_REQUEST);
}

/// CT3, CT6, SF2: a unit class is a value, the hook ran, and both kinds of functions can be called.
#[tokio::test]
async fn values_and_hooks() {
    let mut app = Factory::create::<AppModule>().await.unwrap();
    app.init().await.unwrap();
    assert_eq!(auth::Users.name_of(), "user7");
    assert_eq!(AuthService::hash("abc"), "#3");
    assert_eq!(app.get::<Three>().count(), "3 #1 at 12");
    assert_eq!(app.get::<Doubled>().twice(), 4);

    let mut app = Factory::create::<AuthModule>().await.unwrap();
    app.init().await.unwrap();
    assert_eq!(app.get::<AuthService>().describe(), "#1 at 12");
    let (clock, users) = app.get::<AuthService>().share();
    assert_eq!((clock.hour(), users.name_of()), (12, "user7".to_owned()));
    assert_eq!(*app.get::<Log>().0.lock().unwrap(), ["init"]);
}

/// CT1-b: a client of a microservice as a dependency.
mod client {
    use super::*;

    /// Names the service.
    pub enum Math {}

    /// Uses the client.
    #[injectable]
    impl MathService {
        fn constructor(client: ClientProxy<Math>);

        /// Tells whether this is the client.
        pub fn has(other: &Arc<ClientProxy<Math>>) -> bool {
            Arc::ptr_eq(&self.client, other)
        }
    }

    /// Provides the client, which connects on first use.
    #[module(
        providers = [
            MathService,
            { provide: ClientProxy<Math>, use_value: ClientProxy::new(TcpClient::new("127.0.0.1", 1)) },
        ],
        exports = [MathService, ClientProxy<Math>],
    )]
    pub struct MathModule;

    /// The field is the client of the module.
    #[tokio::test]
    async fn injected() {
        let app = Factory::create::<MathModule>().await.unwrap();
        assert!(app.get::<MathService>().has(&app.get()));
    }
}

/// CT-R2: a block with `new` may have another function called `constructor`.
mod ordinary {
    use super::*;

    /// Service.
    pub struct Words(&'static str);

    #[injectable]
    impl Words {
        /// Creates the class.
        fn new() -> Self {
            Self::constructor("a")
        }

        /// Not the constructor of pravel.
        fn constructor(word: &'static str) -> Self {
            Self(word)
        }
    }

    /// Lists the class.
    #[module(providers = [Words], exports = [Words])]
    pub struct WordsModule;

    /// `new` creates it.
    #[tokio::test]
    async fn created_by_new() {
        let app = Factory::create::<WordsModule>().await.unwrap();
        assert_eq!(app.get::<Words>().0, "a");
    }
}

/// CT-R17: every kind of type without `Arc`.
mod short {
    use super::*;

    /// Has a generic parameter.
    pub struct Table<T>(PhantomData<T>);

    /// Trait with other bounds.
    pub trait Greeter {
        /// Greets.
        fn greet(&self) -> &'static str;
    }

    /// Greets in English.
    pub struct English;

    impl Greeter for English {
        /// Returns a greeting.
        fn greet(&self) -> &'static str {
            "hello"
        }
    }

    /// A number with a type of its own.
    pub struct Port(u16);

    /// Uses them.
    #[injectable]
    impl Mixed {
        fn constructor(
            table: Table<Cat>,
            greeter: dyn Greeter + Send + Sync,
            port: self::Port,
            number: Arc<u16>,
            reflector: pravel::Reflector,
            marker: std::marker::PhantomData<Dog>,
        );

        /// Uses the fields with their types.
        pub fn describe() -> String {
            let _: (&Arc<Table<Cat>>, &Reflector) = (&self.table, &self.reflector);
            let greeter: Arc<dyn Greeter + Send + Sync> = self.greeter.clone();
            let task = std::thread::spawn(move || greeter.greet());
            format!("{} {} {}", task.join().unwrap(), self.port.0, self.number)
        }
    }

    /// Provides them.
    #[module(
        providers = [
            Mixed,
            { provide: Table<Cat>, use_value: Table(PhantomData) },
            { provide: dyn Greeter + Send + Sync, use_value: English },
            { provide: Port, use_value: Port(80) },
            { provide: u16, use_value: 7 },
        ],
        exports = [Mixed],
    )]
    pub struct MixedModule;

    /// The class gets every one.
    #[tokio::test]
    async fn injected() {
        let app = Factory::create::<MixedModule>().await.unwrap();
        assert_eq!(app.get::<Mixed>().describe(), "hello 80 7");
    }
}
