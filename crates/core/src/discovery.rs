//! Finding what classes offer to crates on top of the core (`DiscoveryService` of `@nestjs/core`).

use std::{
    any::{Any, TypeId},
    sync::Arc,
};

use crate::{AppError, ModuleBuilder};

/// A class with something for a crate on top of the core, such as event listeners or scheduled jobs
/// (`DiscoveryService`). `#[module]` finds it on providers, controllers and enhancers, as it finds lifecycle hooks;
/// by hand, call [`ModuleBuilder::discover`].
///
/// A class implements it once. One that offers several kinds of items adds all of them in one `discover`.
pub trait Discoverable: Send + Sync + 'static {
    /// Adds what this instance offers. Called once for each instance, while its module is configured.
    fn discover(self: &Arc<Self>, found: &mut Discovered);
}

/// One thing that an instance offers.
pub(crate) struct Item {
    /// Type of the item, which a collector asks for.
    pub(crate) type_id: TypeId,
    /// The item, which is an `Arc<T>` for the `T` of `type_id`.
    pub(crate) value: Arc<dyn Any + Send + Sync>,
    /// Name of the type, for the warning about an item that nothing collects.
    pub(crate) type_name: &'static str,
}

/// What the instances of a module offer.
#[derive(Default)]
pub struct Discovered {
    pub(crate) items: Vec<Item>,
}

impl Discovered {
    /// Adds one item. The module that collects `T` with [`ModuleBuilder::collect`] receives it.
    pub fn add<T: Send + Sync + 'static>(&mut self, item: T) {
        self.items.push(Item {
            type_id: TypeId::of::<T>(),
            value: Arc::new(item),
            type_name: std::any::type_name::<T>(),
        });
    }
}

/// What a collector is given: the items of its type, each one as an `Arc<dyn Any>`.
type Items = Vec<Arc<dyn Any + Send + Sync>>;

/// Erased call of one collector.
type Take = Box<dyn Fn(Items) -> Result<(), AppError> + Send + Sync>;

/// A request of a module for every item of one type.
pub(crate) struct Collector {
    pub(crate) type_id: TypeId,
    take: Take,
}

impl Collector {
    /// Hands over the items.
    fn call(&self, items: Items) -> Result<(), AppError> {
        (self.take)(items)
    }
}

impl ModuleBuilder {
    /// Records what a provider, controller or enhancer offers (`DiscoveryService`). A second call for the same
    /// instance does nothing. Does nothing for an enhancer that a test replaced, as for its hooks.
    pub fn discover<T: Discoverable>(&mut self, target: &Arc<T>) -> &mut Self {
        #[cfg(feature = "__testing")]
        if crate::overrides::is_replaced_enhancer::<T>() {
            return self;
        }
        let id = (TypeId::of::<T>(), Arc::as_ptr(target).addr());
        if self.discovered_from.contains(&id) {
            return self;
        }
        self.discovered_from.push(id);
        let mut found = Discovered::default();
        target.discover(&mut found);
        self.discovered.extend(found.items);
        self
    }

    /// Takes every `T` that any module of the application offers (`getProviders` of `DiscoveryService`). `take`
    /// runs once, when the application initializes, before the first lifecycle hook, also when there is no item.
    /// An error aborts the start.
    pub fn collect<T, F>(&mut self, take: F) -> &mut Self
    where
        T: Send + Sync + 'static,
        F: Fn(Vec<Arc<T>>) -> Result<(), AppError> + Send + Sync + 'static,
    {
        self.collectors.push(Collector {
            type_id: TypeId::of::<T>(),
            take: Box::new(move |items| {
                take(
                    items
                        .into_iter()
                        .filter_map(|item| item.downcast::<T>().ok())
                        .collect(),
                )
            }),
        });
        self
    }
}

/// Hands the items of `modules`, given in the order of the init hooks, to the collectors of all of them. Logs a
/// warning for each type that nothing collects. Stops at the first error of a collector.
pub(crate) fn deliver(modules: &[&ModuleBuilder]) -> Result<(), AppError> {
    let items = || modules.iter().flat_map(|module| &module.discovered);
    for module in modules {
        for collector in &module.collectors {
            let own = items().filter(|item| item.type_id == collector.type_id);
            collector.call(own.map(|item| item.value.clone()).collect())?;
        }
    }
    let mut ignored: Vec<(TypeId, &'static str, usize)> = Vec::new();
    let collected = |type_id| {
        modules
            .iter()
            .any(|module| module.collectors.iter().any(|c| c.type_id == type_id))
    };
    for item in items().filter(|item| !collected(item.type_id)) {
        match ignored.iter_mut().find(|(id, ..)| *id == item.type_id) {
            Some((_, _, count)) => *count += 1,
            None => ignored.push((item.type_id, item.type_name, 1)),
        }
    }
    for (_, name, count) in ignored {
        tracing::warn!(
            "{count} `{}` are declared but no module collects them: import the module of the crate they come from",
            short_name(name)
        );
    }
    Ok(())
}

/// Removes the module path from a type name: `a::b::Listener<c::D>` becomes `Listener<D>`.
fn short_name(name: &str) -> String {
    let mut short = String::new();
    let mut word = String::new();
    for character in name.chars() {
        if character.is_alphanumeric() || character == '_' {
            word.push(character);
        } else if character == ':' {
            word.clear();
        } else {
            short.push_str(&word);
            word.clear();
            short.push(character);
        }
    }
    short.push_str(&word);
    short
}

#[cfg(test)]
mod tests {
    use std::{
        cell::RefCell,
        sync::{Arc, Mutex},
    };

    use pravel_common::{OnModuleInit, Result};

    use super::*;
    use crate::{Factory, Module, NoHttp, test_log::Captured};

    thread_local! {
        /// What happened in the current test. Each test runs on its own thread.
        static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    /// Appends an event to the log of the current test.
    fn record(event: impl Into<String>) {
        LOG.with_borrow_mut(|log| log.push(event.into()));
    }

    /// Returns the events so far and clears the log.
    fn take_log() -> Vec<String> {
        LOG.take()
    }

    /// An item that a crate on top of the core would collect.
    struct Listener(&'static str);

    /// An item that nothing collects.
    struct Orphan;

    /// A class that offers the listeners and one orphan, as `#[injectable]` with `#[on_event]` would write it.
    struct Service {
        name: &'static str,
        orphans: bool,
    }

    impl Discoverable for Service {
        /// Adds a listener named after the class, and an orphan when asked.
        fn discover(self: &Arc<Self>, found: &mut Discovered) {
            record(format!("discover {}", self.name));
            found.add(Listener(self.name));
            if self.orphans {
                found.add(Orphan);
                found.add(Orphan);
            }
        }
    }

    impl OnModuleInit for Service {
        /// Records the hook.
        async fn on_module_init(&self) -> Result<()> {
            record(format!("init {}", self.name));
            Ok(())
        }
    }

    /// A module with a service, which asks for the listeners when `collects` is set.
    struct Lib<const COLLECTS: bool>;

    impl<const COLLECTS: bool> Module for Lib<COLLECTS> {
        type Imports = ();

        /// Creates the module.
        async fn create((): ()) -> Result<Self> {
            Ok(Self)
        }

        /// Collects the listeners and records their names.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            if COLLECTS {
                module.collect::<Listener, _>(|listeners| {
                    let names: Vec<_> = listeners.iter().map(|listener| listener.0).collect();
                    record(format!("collected {}", names.join(",")));
                    Ok(())
                });
            }
        }
    }

    /// Root module: imports `Lib`, has two services and a hook, and discovers them in the order given.
    struct Root;

    impl Module for Root {
        type Imports = (Arc<Lib<true>>,);

        /// Creates the module.
        async fn create(_imports: Self::Imports) -> Result<Self> {
            Ok(Self)
        }

        /// Discovers `first` twice and `second` once, with a hook on `first`.
        fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
            let first = Arc::new(Service {
                name: "first",
                orphans: false,
            });
            let second = Arc::new(Service {
                name: "second",
                orphans: false,
            });
            module
                .discover(&first)
                .discover(&second)
                .discover(&first)
                .on_module_init(&first);
        }
    }

    /// DI-R1, DI-R2: the collector of an imported module gets the items of the importer, in order, before the
    /// first hook; an instance that is offered twice counts once (`discover` is called once).
    #[tokio::test]
    async fn di_r1_items_are_delivered_before_the_first_hook() {
        let mut app = Factory::create_with_adapter::<Root, _>(NoHttp)
            .await
            .unwrap();
        app.init().await.unwrap();
        assert_eq!(
            take_log(),
            [
                "discover first",
                "discover second",
                "collected first,second",
                "init first"
            ]
        );
    }

    /// DI-R1: an application context delivers them too.
    #[tokio::test]
    async fn di_r1_an_application_context_delivers_them() {
        let mut context = Factory::create_application_context::<Root>().await.unwrap();
        let events = take_log();
        assert_eq!(
            events,
            [
                "discover first",
                "discover second",
                "collected first,second",
                "init first"
            ]
        );
        context.close().await.unwrap();
    }

    /// DI-R2: a collector is called also when there is no item, and each collector gets its own type.
    #[tokio::test]
    async fn di_r2_a_collector_runs_without_items() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut module = ModuleBuilder::new::<Lib<false>>();
        let sink = seen.clone();
        module.collect::<Listener, _>(move |listeners| {
            sink.lock().unwrap().push(listeners.len());
            Ok(())
        });
        deliver(&[&module]).unwrap();
        assert_eq!(*seen.lock().unwrap(), [0]);
    }

    /// DI-R2: an error of a collector aborts the start, and no hook runs.
    #[tokio::test]
    async fn di_r2_an_error_of_a_collector_aborts_the_start() {
        struct Failing;

        impl Module for Failing {
            type Imports = ();

            /// Creates the module.
            async fn create((): ()) -> Result<Self> {
                Ok(Self)
            }

            /// Collects with a collector that fails, and has a hook that must not run.
            fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
                let service = Arc::new(Service {
                    name: "late",
                    orphans: false,
                });
                module.collect::<Listener, _>(|_| Err(AppError::invalid_handler("A::b", "no")));
                module.on_module_init(&service);
            }
        }

        let mut app = Factory::create_with_adapter::<Failing, _>(NoHttp)
            .await
            .unwrap();
        let error = app.init().await.unwrap_err();
        assert!(matches!(error, AppError::InvalidHandler { .. }));
        assert!(take_log().is_empty());
    }

    /// DI-R3: items that nothing collects give one warning for each type, with their number.
    #[tokio::test]
    async fn di_r3_uncollected_items_give_one_warning_for_each_type() {
        let (captured, _guard) = Captured::install();
        let mut module = ModuleBuilder::new::<Lib<false>>();
        let service = Arc::new(Service {
            name: "a",
            orphans: true,
        });
        module.discover(&service);
        deliver(&[&module]).unwrap();
        let warnings: Vec<_> = captured
            .events()
            .into_iter()
            .filter(|(level, _)| *level == tracing::Level::WARN)
            .map(|(_, text)| text)
            .collect();
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(
            warnings
                .iter()
                .any(|text| text.contains("2 `Orphan` are declared but no module collects them"))
        );
        assert!(
            warnings
                .iter()
                .any(|text| text.contains("1 `Listener` are declared"))
        );
    }

    /// The module path is taken off a type name, also inside type arguments.
    #[test]
    fn short_name_drops_the_module_paths() {
        assert_eq!(short_name("a::b::Listener"), "Listener");
        assert_eq!(short_name("a::Job<b::c::D, u8>"), "Job<D, u8>");
        assert_eq!(short_name("Plain"), "Plain");
    }

    /// An instance that two controllers of one module register is asked once.
    #[test]
    fn an_instance_is_asked_once() {
        let mut module = ModuleBuilder::new::<Lib<false>>();
        let service = Arc::new(Service {
            name: "shared",
            orphans: false,
        });
        module.discover(&service).discover(&service);
        assert_eq!(module.discovered.len(), 1);
        assert_eq!(take_log(), ["discover shared"]);
    }
}
