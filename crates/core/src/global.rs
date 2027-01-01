//! Global modules: providers that every module of an application can inject (`@Global()`).

use std::{marker::PhantomData, sync::Arc};

use pravel_common::{Exception, Result};

use crate::{Module, module::ModuleLoader, module_name};

/// A provider that every module of the application can inject (`@Global()`). `K` is a type of the application, which
/// lets it implement this for a class of another crate. `#[global]` writes it for each export of a module, in place of
/// [`Export`](crate::Export).
pub trait Global<K>: Send + Sync + 'static {
    /// The module that owns the provider.
    type Module: Module;

    /// Returns the shared provider.
    fn export(module: &Self::Module) -> Arc<Self>;
}

/// Marks a provider that comes from a global module, as [`Import`](crate::Import) does for an imported one.
pub struct ViaGlobal<K>(PhantomData<fn() -> K>);

/// Marks a provider that a global module takes from the global module at position `N` of its `imports`.
pub struct ImportGlobal<const N: usize, K>(PhantomData<fn() -> K>);

/// Returns a global provider, creating its module on first use. It is what a constructor parameter of a global
/// provider does in NestJS, for a module written by hand, inside `Module::create`.
/// Fails when the module cannot be created, when it is being created already, and outside the creation of an
/// application. A creation that failed, or whose future was dropped, is tried again by the next one who asks.
pub async fn global<T: ?Sized + Global<K>, K: 'static>() -> Result<Arc<T>> {
    let mut loader = ModuleLoader::current().ok_or_else(|| {
        Exception::from(std::io::Error::other(
            "a global provider is taken while the application is created: call `global` in `Module::create`, and not \
             in a spawned task",
        ))
    })?;
    loader.ensure_created::<T::Module>(module_name::<T>())?;
    let module = loader.load::<T::Module>().await?;
    Ok(T::export(&module))
}
