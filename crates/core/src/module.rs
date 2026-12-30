//! Modules, their imports and exports, and the loader that creates them.

use std::{
    any::{Any, TypeId},
    collections::HashMap,
    future::Future,
    sync::Arc,
};

use pravel_common::{BoxFuture, Result};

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
#[doc(hidden)]
pub struct ModuleLoader {
    /// Position of each module in `modules`.
    positions: HashMap<TypeId, usize>,
    /// Modules in pre-order from the root.
    modules: Vec<LoadedModule>,
    /// Importer and imported positions.
    imports: Vec<(usize, usize)>,
    /// Modules being created, outermost first.
    ancestors: Vec<usize>,
}

/// A module met by the loader.
struct LoadedModule {
    /// The module itself, `None` until it is created.
    instance: Option<Arc<dyn Any + Send + Sync>>,
    builder: ModuleBuilder,
}

impl ModuleLoader {
    /// Creates `M` and everything it imports. Returns the root and the module graph.
    /// Fails with `AppError::Module` at the first module that cannot be created, and with
    /// `AppError::NotStartedByMain`, before any module, when pravel did not start the program.
    pub(crate) async fn load_root<M: Module>() -> Result<(Arc<M>, ModuleGraph), AppError> {
        crate::start::ensure_started()?;
        let mut loader = Self {
            positions: HashMap::new(),
            modules: Vec::new(),
            imports: Vec::new(),
            ancestors: Vec::new(),
        };
        let root = loader.load::<M>().await?;
        let builders = loader.modules.into_iter().map(|module| module.builder);
        let graph = ModuleGraph::new(builders.collect(), &loader.imports);
        Ok((root, graph))
    }

    /// Returns the module `M`, creating it and its imports on first use.
    pub(crate) fn load<M: Module>(&mut self) -> BoxFuture<'_, Result<Arc<M>, AppError>> {
        Box::pin(async move {
            let next = self.modules.len();
            let position = *self.positions.entry(TypeId::of::<M>()).or_insert(next);
            if let Some(importer) = self.ancestors.last() {
                self.imports.push((*importer, position));
            }
            if let Some(known) = self.modules.get(position) {
                let instance = known.instance.clone();
                return instance
                    .and_then(|instance| instance.downcast().ok())
                    .ok_or(AppError::Internal("a cached module is not available"));
            }

            self.modules.push(LoadedModule {
                instance: None,
                builder: ModuleBuilder::new::<M>(),
            });
            self.ancestors.push(position);
            let imports = M::Imports::load(self).await?;
            self.ancestors.pop();

            let created = M::create(imports).await;
            let module = Arc::new(created.map_err(|source| AppError::Module {
                module: module_name::<M>(),
                source,
            })?);
            if let Some(loaded) = self.modules.get_mut(position) {
                loaded.instance = Some(module.clone());
                module.configure(&mut loaded.builder);
            }
            Ok(module)
        })
    }
}
