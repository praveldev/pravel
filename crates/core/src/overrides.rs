//! Replaces providers and enhancers while the modules of a test are created. For `pravel-testing`.
//!
//! Nothing here is read outside [`compile`]: the overrides live in a task-local value that exists only while
//! `compile` runs, so a production start, or another test, never sees them.
//!
//! Every pravel crate requires the exact version of the others, so this module may change in any release.

use std::{
    any::{Any, TypeId, type_name},
    future::Future,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use pravel_common::{
    BoxFuture, CanActivate, ExceptionFilter, Interceptor, PipeTransform, Result, Value,
};

use crate::{
    App, AppError, ApplicationContext, HttpAdapter, Module,
    graph::ModuleGraph,
    module::ModuleLoader,
    module_depth,
    pipeline::{ErasedFilter, ErasedGuard, ErasedInterceptor, ErasedPipe},
};

/// Calls a replacement and shares its result.
type Factory<T> = Arc<dyn Fn() -> BoxFuture<'static, Result<Arc<T>>> + Send + Sync>;

/// What an override applies to. NestJS keeps providers and enhancers apart as well.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Provider,
    Guard,
    Interceptor,
    Pipe,
    Filter,
}

impl Kind {
    /// Returns the name of the method of `pravel-testing` that makes an override of this kind.
    fn method(self) -> &'static str {
        match self {
            Self::Provider => "override_provider",
            Self::Guard => "override_guard",
            Self::Interceptor => "override_interceptor",
            Self::Pipe => "override_pipe",
            Self::Filter => "override_filter",
        }
    }
}

/// One override.
struct Override {
    kind: Kind,
    /// The type, and for an enhancer also its `Arc`, because `#[module]` passes shared ones.
    targets: Vec<TypeId>,
    /// Full name of the type, for error messages.
    name: &'static str,
    /// A `Factory<T>`, or an `Arc<dyn ErasedGuard>` and the like.
    replacement: Box<dyn Any + Send + Sync>,
    used: AtomicBool,
}

/// The replacements of a test.
#[derive(Default)]
pub struct Overrides {
    entries: Vec<Override>,
}

impl Overrides {
    /// Stores an override. It replaces an earlier one of the same kind and type.
    fn put(&mut self, entry: Override) {
        let same =
            |old: &Override| old.kind == entry.kind && old.targets.first() == entry.targets.first();
        self.entries.retain(|old| !same(old));
        self.entries.push(entry);
    }

    /// Replaces the provider `T`. `factory` runs once for each module that declares it. Replaces an earlier override.
    pub fn provider<T, F, Fut>(&mut self, factory: F)
    where
        T: ?Sized + Send + Sync + 'static,
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Arc<T>>> + Send + 'static,
    {
        let factory: Factory<T> = Arc::new(move || Box::pin(factory()));
        self.put(Override {
            kind: Kind::Provider,
            targets: vec![TypeId::of::<T>()],
            name: type_name::<T>(),
            replacement: Box::new(factory),
            used: AtomicBool::new(false),
        });
    }

    /// Stores the replacement of an enhancer `E`, which is found by the type and by the `Arc` of the type.
    fn enhancer<E: 'static>(&mut self, kind: Kind, replacement: Box<dyn Any + Send + Sync>) {
        self.put(Override {
            kind,
            targets: vec![TypeId::of::<E>(), TypeId::of::<Arc<E>>()],
            name: type_name::<E>(),
            replacement,
            used: AtomicBool::new(false),
        });
    }

    /// Replaces the guard `G`, wherever a module or controller registers it.
    pub fn guard<G: CanActivate>(&mut self, replacement: impl CanActivate) {
        let replacement: Arc<dyn ErasedGuard> = Arc::new(replacement);
        self.enhancer::<G>(Kind::Guard, Box::new(replacement));
    }

    /// Replaces the interceptor `I`, wherever a module or controller registers it.
    pub fn interceptor<I: Interceptor>(&mut self, replacement: impl Interceptor) {
        let replacement: Arc<dyn ErasedInterceptor> = Arc::new(replacement);
        self.enhancer::<I>(Kind::Interceptor, Box::new(replacement));
    }

    /// Replaces the route-level pipe `P`, wherever a module or controller registers it.
    pub fn pipe<P: PipeTransform<Value, Output = Value>>(
        &mut self,
        replacement: impl PipeTransform<Value, Output = Value>,
    ) {
        let replacement: Arc<dyn ErasedPipe> = Arc::new(replacement);
        self.enhancer::<P>(Kind::Pipe, Box::new(replacement));
    }

    /// Replaces the exception filter `F`, wherever a module or controller registers it.
    pub fn filter<F: ExceptionFilter>(&mut self, replacement: impl ExceptionFilter) {
        let replacement: Arc<dyn ErasedFilter> = Arc::new(replacement);
        self.enhancer::<F>(Kind::Filter, Box::new(replacement));
    }
}

/// What happens while `compile` runs.
struct Session {
    overrides: Overrides,
    created: Mutex<Vec<Created>>,
}

/// A provider or controller that was created. `instance` holds an `Arc<T>`.
struct Created {
    id: TypeId,
    instance: Box<dyn Any + Send + Sync>,
}

impl Session {
    /// Creates a session that has created nothing yet.
    fn new(overrides: Overrides) -> Self {
        Self {
            overrides,
            created: Mutex::new(Vec::new()),
        }
    }

    /// Fails with `AppError::Testing` that lists every override which replaced nothing.
    fn check_used(&self) -> Result<(), AppError> {
        let unused: Vec<String> = self
            .overrides
            .entries
            .iter()
            .filter(|entry| !entry.used.load(Ordering::Relaxed))
            .map(|entry| format!("`{}::<{}>`", entry.kind.method(), entry.name))
            .collect();
        if unused.is_empty() {
            return Ok(());
        }
        Err(AppError::Testing(format!(
            "these overrides replaced nothing: {}. {ADVICE}",
            unused.join(", ")
        )))
    }
}

/// Advice that follows an error about a type no module created.
const ADVICE: &str = "Use the type that stands in `provide:`, and check that the root module imports the module that declares it. A hand-written module must create the provider through `ProviderCell`";

tokio::task_local! {
    /// The session of the `compile` that is running in this task.
    static SESSION: Arc<Session>;
}

/// Finds the newest override of a kind that targets `id`, marks it used, and reads it. `None` outside a test.
fn find<R>(kind: Kind, id: TypeId, read: impl FnOnce(&Override) -> Option<R>) -> Option<R> {
    SESSION
        .try_with(|session| {
            let entries = session.overrides.entries.iter().rev();
            let entry = entries
                .into_iter()
                .find(|entry| entry.kind == kind && entry.targets.contains(&id))?;
            entry.used.store(true, Ordering::Relaxed);
            read(entry)
        })
        .ok()
        .flatten()
}

/// Reads the shared replacement of an enhancer of the given kind.
fn enhancer<T: 'static, E: ?Sized + 'static>(kind: Kind) -> Option<Arc<E>> {
    find(kind, TypeId::of::<T>(), |entry| {
        entry.replacement.downcast_ref::<Arc<E>>().cloned()
    })
}

/// Returns the future of the replacement of `T`, or `None` outside a test or without an override. Marks it as used.
pub(crate) fn provider<T: ?Sized + Send + Sync + 'static>()
-> Option<BoxFuture<'static, Result<Arc<T>>>> {
    find(Kind::Provider, TypeId::of::<T>(), |entry| {
        let factory = entry.replacement.downcast_ref::<Factory<T>>()?;
        Some(factory())
    })
}

/// Returns the replacement of the guard `G`, or `None`. Marks it as used.
pub(crate) fn guard<G: CanActivate>() -> Option<Arc<dyn ErasedGuard>> {
    enhancer::<G, dyn ErasedGuard>(Kind::Guard)
}

/// Returns the replacement of the interceptor `I`, or `None`. Marks it as used.
pub(crate) fn interceptor<I: Interceptor>() -> Option<Arc<dyn ErasedInterceptor>> {
    enhancer::<I, dyn ErasedInterceptor>(Kind::Interceptor)
}

/// Returns the replacement of the route-level pipe `P`, or `None`. Marks it as used.
pub(crate) fn pipe<P: PipeTransform<Value, Output = Value>>() -> Option<Arc<dyn ErasedPipe>> {
    enhancer::<P, dyn ErasedPipe>(Kind::Pipe)
}

/// Returns the replacement of the exception filter `F`, or `None`. Marks it as used.
pub(crate) fn filter<F: ExceptionFilter>() -> Option<Arc<dyn ErasedFilter>> {
    enhancer::<F, dyn ErasedFilter>(Kind::Filter)
}

/// Tells whether `T` is an enhancer that was replaced. Does not mark it as used.
pub(crate) fn is_replaced_enhancer<T: 'static>() -> bool {
    SESSION
        .try_with(|session| {
            session.overrides.entries.iter().any(|entry| {
                entry.kind != Kind::Provider && entry.targets.contains(&TypeId::of::<T>())
            })
        })
        .unwrap_or(false)
}

/// Remembers an instance for `Compiled::get`. Does nothing outside a test.
pub(crate) fn record<T: ?Sized + Send + Sync + 'static>(instance: &Arc<T>) {
    // A poisoned lock only means another task panicked; the list is still usable.
    let _ = SESSION.try_with(|session| {
        let mut created = session
            .created
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        created.push(Created {
            id: TypeId::of::<T>(),
            instance: Box::new(Arc::clone(instance)),
        });
    });
}

/// Creates `M` and everything it imports, with the overrides. Runs no hook. Fails when a module fails to build, or
/// with `AppError::Testing` when an override was not used.
pub async fn compile<M: Module>(overrides: Overrides) -> Result<Compiled<M>, AppError> {
    // Does not compile when modules import each other in a cycle.
    let _ = const { module_depth::<M>() };
    let session = Arc::new(Session::new(overrides));
    let (root, graph) = SESSION
        .scope(session.clone(), ModuleLoader::load_root::<M>())
        .await?;
    session.check_used()?;
    Ok(Compiled {
        root,
        graph,
        session,
    })
}

/// The created modules, not yet an application.
pub struct Compiled<M> {
    root: Arc<M>,
    graph: ModuleGraph,
    session: Arc<Session>,
}

impl<M: Module> Compiled<M> {
    /// Returns an instance created through a `ProviderCell`, or a controller. Fails when there is none or several.
    pub fn get<T: ?Sized + Send + Sync + 'static>(&self) -> Result<Arc<T>, AppError> {
        let created = self
            .session
            .created
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut found: Vec<Arc<T>> = Vec::new();
        for entry in created.iter().filter(|entry| entry.id == TypeId::of::<T>()) {
            let Some(instance) = entry.instance.downcast_ref::<Arc<T>>() else {
                continue;
            };
            let known = found
                .iter()
                .any(|other| Arc::as_ptr(other).addr() == Arc::as_ptr(instance).addr());
            if !known {
                found.push(Arc::clone(instance));
            }
        }
        let name = type_name::<T>();
        let mut found = found.into_iter();
        match (found.next(), found.next()) {
            (Some(instance), None) => Ok(instance),
            (None, _) => Err(AppError::Testing(format!(
                "no module created `{name}`. {ADVICE}"
            ))),
            (Some(_), Some(_)) => Err(AppError::Testing(format!(
                "two modules have their own `{name}`: `get` cannot choose"
            ))),
        }
    }

    /// Continues as `Factory::create_with_adapter` does.
    pub fn into_app<A: HttpAdapter>(self, adapter: A) -> App<M, A> {
        App::new(self.root, self.graph, adapter)
    }

    /// Continues as `Factory::create_application_context` does. Fails when a hook fails.
    pub async fn into_context(self) -> Result<ApplicationContext<M>, AppError> {
        ApplicationContext::start(self.root, self.graph).await
    }
}
