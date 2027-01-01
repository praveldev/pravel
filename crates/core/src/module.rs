//! Modules, their imports and exports, and the loader that creates them.

use std::{
    any::{Any, TypeId},
    collections::HashMap,
    future::Future,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use pravel_common::{BoxFuture, Exception, Result};

use crate::{AppError, ModuleBuilder, graph::ModuleGraph, module_name};

/// A module (`@Module()`). The struct holds its providers; private fields are the non-exported ones.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a module",
    note = "put `#[module(..)]` on the struct; a provider belongs in `providers`, not in `imports`"
)]
pub trait Module: Send + Sync + Sized + 'static {
    /// Tuple of `Arc<OtherModule>`, or `()` (`imports`).
    type Imports: ModuleImports;

    /// Gives the error for an import cycle a place in the module. `#[module]` sets it; do not set it by hand.
    ///
    /// Its value is not used, so setting it cannot hide a cycle: [`ModuleDepth`] always follows `Imports`.
    #[doc(hidden)]
    const IMPORT_CYCLE_CHECK: usize = 0;

    /// Builds the module's providers (`providers`). Called once per application. An error aborts creation.
    fn create(imports: Self::Imports) -> impl Future<Output = Result<Self>> + Send;

    /// Declares controllers, global components and lifecycle hooks (`controllers`, `APP_GUARD` and similar).
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        let _ = module;
    }

    /// Returns an exported provider. Does not compile unless `Self: Export<T>`.
    fn get<T: ?Sized>(&self) -> Arc<T>
    where
        Self: Export<T>,
    {
        <Self as Export<T>>::export(self)
    }
}

/// One entry of a module's `exports`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` does not export `{T}`",
    label = "`{T}` is not exported by this module",
    note = "if `{Self}` owns `{T}`, export it there; if another module owns it, import that module; if it belongs to your module, add it to `providers`",
    note = "a provider registered as `dyn Trait` is asked for as `Arc<dyn Trait>`, not as the type behind it",
    note = "pravel's own `Reflector` is taken by value, without `Arc`, and needs no provider"
)]
pub trait Export<T: ?Sized>: Module {
    /// Returns the shared provider.
    fn export(&self) -> Arc<T>;
}

/// Prevents implementing [`ModuleImports`] outside this crate.
mod sealed {
    /// Marker implemented for the supported import lists.
    pub trait Sealed {}
}

/// List of imported modules: `()` and tuples of 1 to 16 `Arc<M: Module>`. Sealed.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a valid import list",
    note = "use a tuple such as `(Arc<UsersModule>,)`"
)]
pub trait ModuleImports: sealed::Sealed + Send + Sized + 'static {
    /// Largest import height among the listed modules.
    #[doc(hidden)]
    const DEPTH: usize;

    /// Creates or reuses every imported module. Fails when one of them fails to build.
    #[doc(hidden)]
    fn load(loader: &mut ModuleLoader) -> impl Future<Output = Result<Self, AppError>> + Send;
}

/// Height of a module in the import graph. Computing it for a cyclic graph does not compile.
/// Blanket-implemented, so a module cannot override it.
#[doc(hidden)]
pub trait ModuleDepth: Module {
    /// One more than the largest height among the imports.
    const DEPTH: usize;
}

impl<M: Module> ModuleDepth for M {
    const DEPTH: usize = {
        // Evaluated first, so that the error for a cycle goes through the constant of the module, whose span
        // `#[module]` chooses. The result comes from `Imports` alone, whatever the constant says.
        let _location = M::IMPORT_CYCLE_CHECK;
        1 + <M::Imports as ModuleImports>::DEPTH
    };
}

/// Returns the import height of `M`.
///
/// Put `const _: usize = module_depth::<AppModule>();` next to the root module to make `cargo check`
/// report import cycles. Without that line only `cargo build` and `cargo test` do.
pub const fn module_depth<M: Module>() -> usize {
    <M as ModuleDepth>::DEPTH
}

/// Returns the larger number; `Ord::max` is not usable in constants.
pub(crate) const fn larger(a: usize, b: usize) -> usize {
    if a > b { a } else { b }
}

impl sealed::Sealed for () {}

impl ModuleImports for () {
    const DEPTH: usize = 0;

    /// Loads nothing.
    async fn load(_loader: &mut ModuleLoader) -> Result<Self, AppError> {
        Ok(())
    }
}

/// Implements [`ModuleImports`] for one tuple size.
macro_rules! impl_module_imports {
    ($($module:ident)+) => {
        impl<$($module: Module),+> sealed::Sealed for ($(Arc<$module>,)+) {}

        impl<$($module: Module),+> ModuleImports for ($(Arc<$module>,)+) {
            const DEPTH: usize = {
                let depth = 0;
                $(let depth = larger(depth, <$module as ModuleDepth>::DEPTH);)+
                depth
            };

            /// Loads the modules from left to right.
            async fn load(loader: &mut ModuleLoader) -> Result<Self, AppError> {
                Ok(($(loader.load::<$module>().await?,)+))
            }
        }
    };
}

impl_module_imports!(A);
impl_module_imports!(A B);
impl_module_imports!(A B C);
impl_module_imports!(A B C D);
impl_module_imports!(A B C D E);
impl_module_imports!(A B C D E F);
impl_module_imports!(A B C D E F G);
impl_module_imports!(A B C D E F G H);
impl_module_imports!(A B C D E F G H I);
impl_module_imports!(A B C D E F G H I J);
impl_module_imports!(A B C D E F G H I J K);
impl_module_imports!(A B C D E F G H I J K L);
impl_module_imports!(A B C D E F G H I J K L M);
impl_module_imports!(A B C D E F G H I J K L M N);
impl_module_imports!(A B C D E F G H I J K L M N O);
impl_module_imports!(A B C D E F G H I J K L M N O P);

/// Creates each module once and records the import graph. Used only while the application is created.
///
/// A handle: the clones share the modules, and each knows which modules are waiting for its own.
#[doc(hidden)]
#[derive(Clone)]
pub struct ModuleLoader {
    shared: Arc<Mutex<Loaded>>,
    /// Modules being created for one another, outermost first. The last one is the one that asks.
    ancestors: Vec<usize>,
}

/// What the handles of a [`ModuleLoader`] share. Its lock is never held over an `.await` or a call of user code.
#[derive(Default)]
struct Loaded {
    /// Position of each module in `modules`.
    positions: HashMap<TypeId, usize>,
    /// Modules in pre-order from the root.
    modules: Vec<LoadedModule>,
    /// Importer and imported positions.
    imports: Vec<(usize, usize)>,
}

/// A module met by the loader.
struct LoadedModule {
    /// The module itself, `None` until it is created.
    instance: Option<Arc<dyn Any + Send + Sync>>,
    /// Whether its creation is under way. A failed or dropped one is not.
    is_creating: bool,
    builder: ModuleBuilder,
}

/// Ends the creation of the module at a position, also when it fails or its future is dropped, so that the next one who
/// asks tries again.
struct Creation(ModuleLoader, usize);

impl Drop for Creation {
    /// Marks the module as no longer being created.
    fn drop(&mut self) {
        if let Some(module) = self.0.lock().modules.get_mut(self.1) {
            module.is_creating = false;
        }
    }
}

tokio::task_local! {
    /// The loader as the module whose `create` is running sees it, for [`global`](crate::global).
    static LOADER: ModuleLoader;
}

impl ModuleLoader {
    /// Creates `M` and everything it imports. Returns the root and the module graph.
    /// Fails with `AppError::Module` at the first module that cannot be created, and with
    /// `AppError::NotStartedByMain`, before any module, when pravel did not start the program.
    pub(crate) async fn load_root<M: Module>() -> Result<(Arc<M>, ModuleGraph), AppError> {
        crate::start::ensure_started()?;
        let mut loader = Self {
            shared: Arc::default(),
            ancestors: Vec::new(),
        };
        let root = loader.load::<M>().await?;
        let loaded = std::mem::take(&mut *loader.lock());
        // A module that failed and was not asked for again is not part of the application.
        let modules = loaded.modules.iter().enumerate();
        let created = modules.filter(|(_, module)| module.instance.is_some());
        let created: Vec<usize> = created.map(|(position, _)| position).collect();
        let at = |position: &usize| created.binary_search(position).ok();
        let imports = loaded.imports.iter();
        let imports: Vec<_> = imports
            .filter_map(|(importer, imported)| Some((at(importer)?, at(imported)?)))
            .collect();
        let modules = loaded.modules.into_iter();
        let builders = modules.filter(|module| module.instance.is_some());
        let graph = ModuleGraph::new(builders.map(|module| module.builder).collect(), &imports);
        Ok((root, graph))
    }

    /// Returns the loader of the `create` that runs in this task, or `None` outside one.
    pub(crate) fn current() -> Option<Self> {
        LOADER.try_with(Clone::clone).ok()
    }

    /// Returns the module `M`, creating it and its imports on first use.
    pub(crate) fn load<M: Module>(&mut self) -> BoxFuture<'_, Result<Arc<M>, AppError>> {
        Box::pin(async move {
            let position = {
                let mut loaded = self.lock();
                let next = loaded.modules.len();
                let position = *loaded.positions.entry(TypeId::of::<M>()).or_insert(next);
                if let Some(importer) = self.ancestors.last() {
                    loaded.imports.push((*importer, position));
                }
                if let Some(known) = loaded.modules.get(position) {
                    let instance = known.instance.clone();
                    if let Some(instance) = instance.and_then(|instance| instance.downcast().ok()) {
                        return Ok(instance);
                    }
                    if known.is_creating {
                        return Err(AppError::Module {
                            module: module_name::<M>(),
                            source: being_created(format!(
                                "a module is asked for while it is being created: {}",
                                chain(&loaded, &self.ancestors, position)
                            )),
                        });
                    }
                } else {
                    loaded.modules.push(LoadedModule {
                        instance: None,
                        is_creating: false,
                        builder: ModuleBuilder::new::<M>(),
                    });
                }
                if let Some(module) = loaded.modules.get_mut(position) {
                    module.is_creating = true;
                }
                position
            };

            let _creation = Creation(self.clone(), position);
            self.ancestors.push(position);
            let imports = M::Imports::load(self).await?;
            let created = LOADER.scope(self.clone(), M::create(imports)).await;
            self.ancestors.pop();

            let module = Arc::new(created.map_err(|source| AppError::Module {
                module: module_name::<M>(),
                source,
            })?);
            let mut builder = ModuleBuilder::new::<M>();
            module.configure(&mut builder);
            if let Some(loaded) = self.lock().modules.get_mut(position) {
                loaded.instance = Some(module.clone());
                loaded.builder = builder;
            }
            Ok(module)
        })
    }

    /// Fails when `M` is being created, which means that whoever asks for it now would wait for itself. `token` is
    /// what was asked for, for the message.
    pub(crate) fn ensure_created<M: Module>(&self, token: &str) -> pravel_common::Result<()> {
        let loaded = self.lock();
        let position = loaded.positions.get(&TypeId::of::<M>()).copied();
        let creating = position.filter(|position| {
            let known = loaded.modules.get(*position);
            known.is_some_and(|known| known.is_creating)
        });
        let Some(position) = creating else {
            return Ok(());
        };
        Err(being_created(format!(
            "`{token}` comes from the global module `{}`, which is being created: {}. Give one of them what it needs \
             without the other",
            module_name::<M>(),
            chain(&loaded, &self.ancestors, position)
        )))
    }

    /// Locks the shared lists. Poison is ignored: they stay usable.
    fn lock(&self) -> MutexGuard<'_, Loaded> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Writes the names from the module at `position`, which is being created, through the modules that wait for one
/// another back to it. When it is not among `ancestors`, another future that has not finished is creating it, such as a
/// second call of `global` polled at the same time, and all of `ancestors` are written.
fn chain(loaded: &Loaded, ancestors: &[usize], position: usize) -> String {
    let from = ancestors.iter().position(|known| *known == position);
    let waiting = ancestors.iter().skip(from.unwrap_or(0));
    let names = waiting.chain([&position]);
    let names = names.filter_map(|position| loaded.modules.get(*position));
    let names: Vec<_> = names.map(|module| module.builder.name()).collect();
    names.join(" -> ")
}

/// Makes the error of a module that is asked for while it is being created.
fn being_created(message: String) -> Exception {
    Exception::from(std::io::Error::other(message))
}
