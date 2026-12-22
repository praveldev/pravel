//! DM-R: methods that a crate on top of the core calls, with a small crate of that kind in this file.

#![deny(warnings, missing_docs, unreachable_pub, unused_qualifications)]
// Clippy allows `unwrap` in test functions only.
#![allow(clippy::unwrap_used)]

use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering},
};

use pravel::{Discoverable, Discovered, prelude::*};

use jobs::{Job, cron, interval, on_event};

/// Stands for a crate such as `pravel-schedule`.
mod jobs {
    use pravel::{BoxFuture, Discovered, Outcome, prelude::*};

    /// A method that was found.
    pub(crate) struct Job {
        pub(crate) trigger: String,
        pub(crate) method: &'static str,
        pub(crate) run: Box<dyn Fn() -> BoxFuture<'static, Result<()>> + Send + Sync>,
    }

    /// When a job runs.
    pub(crate) struct Schedule(String);

    /// Runs a job at the times of an expression.
    pub(crate) fn cron(expression: &str) -> Schedule {
        Schedule(expression.to_owned())
    }

    /// Runs a job every so many milliseconds.
    pub(crate) fn interval(milliseconds: u64) -> Schedule {
        Schedule(milliseconds.to_string())
    }

    impl Schedule {
        /// Sets the time zone.
        pub(crate) fn time_zone(self, zone: &str) -> Self {
            Self(format!("{} in {zone}", self.0))
        }

        /// Adds a job.
        pub(crate) fn bind<F, Fut>(self, found: &mut Discovered, method: &'static str, run: F)
        where
            F: Fn() -> Fut + Send + Sync + 'static,
            Fut: Future<Output: Outcome> + Send + 'static,
        {
            found.add(Job {
                trigger: self.0,
                method,
                run: Box::new(move || {
                    let job = run();
                    Box::pin(async move { job.await.into_outcome() })
                }),
            });
        }
    }

    /// An event that a listener waits for.
    pub(crate) struct Listener(&'static str);

    /// Runs a method when an event comes.
    pub(crate) fn on_event(name: &'static str) -> Listener {
        Listener(name)
    }

    impl Listener {
        /// Adds a job that gets the default event.
        pub(crate) fn bind<E, F, Fut>(self, found: &mut Discovered, method: &'static str, run: F)
        where
            E: Default + 'static,
            F: Fn(E) -> Fut + Send + Sync + 'static,
            Fut: Future<Output: Outcome> + Send + 'static,
        {
            Schedule(self.0.to_owned()).bind(found, method, move || run(E::default()));
        }
    }
}

/// What the methods did, in the order of the calls.
static CALLS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Records what the methods do.
#[injectable]
pub struct Totals;

impl Totals {
    /// Records a call.
    fn note(&self, text: &str) {
        CALLS.lock().unwrap().push(text.to_owned());
    }
}

/// An event.
#[derive(Default)]
pub struct Created {
    id: u8,
}

/// The class of the spec, with a method of every form.
#[injectable]
impl Tasks {
    /// Takes what records the calls.
    fn constructor(totals: Totals);

    /// Runs at an expression with an option.
    #[cron("0 0 3 * * *", time_zone = "Europe/Paris")]
    async fn clean_up() -> Result<()> {
        self.totals.note("clean_up");
        Ok(())
    }

    /// Fails with an error that is no `Exception`.
    #[on(interval(5))]
    #[interval(6)]
    fn parse(&self) -> Result<u8, std::num::ParseIntError> {
        self.totals.note("parse");
        "x".parse()
    }

    /// Takes the event.
    #[on_event("created")]
    async fn on_created(event: Created) {
        self.totals.note(&format!("created {}", event.id));
    }

    /// Is not compiled.
    #[cfg(any())]
    #[interval(7)]
    fn missing() -> Missing {}

    /// Does not use `self`.
    #[interval(8)]
    fn idle() {}

    /// Is an ordinary method.
    pub fn is_ready() -> bool {
        let _ = &self.totals;
        Self::yes()
    }

    /// Is an ordinary function.
    fn yes() -> bool {
        true
    }
}

/// A generic class with `new` in another block than its methods.
pub struct Cache<T> {
    rounds: AtomicUsize,
    value: T,
}

#[injectable]
impl<T: Default + Send + Sync + 'static> Cache<T> {
    /// Creates the class with an empty value.
    fn new() -> Self {
        Self {
            rounds: AtomicUsize::new(0),
            value: T::default(),
        }
    }
}

#[injectable]
impl<T: Default + Send + Sync + 'static> Cache<T> {
    /// Counts a round.
    #[interval(9)]
    async fn refresh() {
        let _ = &self.value;
        self.rounds.fetch_add(1, Ordering::SeqCst);
    }
}

/// A class without dependencies, which the block declares.
#[injectable]
impl Lonely {
    /// Does nothing.
    #[interval(10)]
    fn run() {}
}

/// A controller, whose block with the routes cannot have such a method.
pub struct Desk;

#[controller("desk")]
impl Desk {
    /// Creates the controller.
    fn new() -> Self {
        Self
    }

    /// Answers.
    #[get]
    fn index() -> u8 {
        1
    }
}

#[injectable]
impl Desk {
    /// Does nothing.
    #[interval(11)]
    fn tidy() {}
}

/// The same as `Lonely`, by hand.
#[injectable]
pub struct Manual;

impl Manual {
    /// Does nothing.
    fn run(&self) {}
}

impl Discoverable for Manual {
    /// Adds the method.
    fn discover(self: &Arc<Self>, found: &mut Discovered) {
        let this = self.clone();
        interval(10).bind(found, "Manual::run", move || {
            let this = this.clone();
            async move { this.run() }
        });
    }
}

/// The jobs that the application found.
static JOBS: Mutex<Vec<Arc<Job>>> = Mutex::new(Vec::new());

/// Collects the jobs, as the module of such a crate does.
struct JobsModule;

impl Module for JobsModule {
    type Imports = ();

    /// Creates the module.
    async fn create((): ()) -> Result<Self> {
        Ok(Self)
    }

    /// Asks for the jobs.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.collect::<Job, _>(|jobs| {
            *JOBS.lock().unwrap() = jobs;
            Ok(())
        });
    }
}

/// Lists the classes in `providers`.
#[module(
    imports = [JobsModule],
    controllers = [Desk],
    providers = [Totals, Tasks, Cache<String>, Lonely, Manual],
    exports = [Tasks, Cache<String>],
)]
struct AppModule;

/// DM-R1 to DM-R5: `#[module]` finds the methods, each once, and they run on the instance that others inject.
#[tokio::test]
async fn methods_are_found_and_run() {
    let app = Factory::create_application_context::<AppModule>()
        .await
        .unwrap();
    let jobs = std::mem::take(&mut *JOBS.lock().unwrap());
    // Classes without dependencies come first, as for lifecycle hooks.
    let found: Vec<_> = jobs
        .iter()
        .map(|job| (job.trigger.as_str(), job.method))
        .collect();
    assert_eq!(
        found,
        [
            ("9", "Cache::refresh"),
            ("10", "Lonely::run"),
            ("10", "Manual::run"),
            ("0 0 3 * * * in Europe/Paris", "Tasks::clean_up"),
            ("5", "Tasks::parse"),
            ("6", "Tasks::parse"),
            ("created", "Tasks::on_created"),
            ("8", "Tasks::idle"),
            ("11", "Desk::tidy"),
        ]
    );
    let mut failed = Vec::new();
    for job in &jobs {
        if let Err(error) = (job.run)().await {
            failed.push(error.to_string());
        }
    }
    let error = "invalid digit found in string";
    assert_eq!(failed, [error, error]);
    assert_eq!(
        *CALLS.lock().unwrap(),
        ["clean_up", "parse", "parse", "created 0"]
    );
    assert!(app.get::<Tasks>().is_ready());
    let cache = app.get::<Cache<String>>();
    assert_eq!(cache.rounds.load(Ordering::SeqCst), 1);
}
