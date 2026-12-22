//! Configurable modules: the options a module reads, chosen by the application that imports it.

use std::{future::Future, marker::PhantomData, sync::Arc};

use pravel_common::Result;

use crate::{Export, Module, ModuleImports};

/// Options of a configurable module, chosen by the application that imports it (`ConfigurableModuleBuilder`,
/// `forRoot` and `forRootAsync`). Implemented by a marker type of the application; the module is generic over it.
#[diagnostic::on_unimplemented(
    message = "`{Self}` does not implement `ModuleOptions`",
    label = "not the options of a module",
    note = "implement `ModuleOptions` for the marker: it is the `forRoot` of this module"
)]
pub trait ModuleOptions: Send + Sync + 'static {
    /// The options the module reads (`OPTIONS_TYPE`, provided under `MODULE_OPTIONS_TOKEN`).
    type Options: Send + Sync + 'static;

    /// Modules the factory reads from (`imports` of `forRootAsync`). `()` for fixed options (`forRoot`).
    type Imports: ModuleImports;

    /// Builds the options (`useValue`, or `useFactory` with `inject`). Called once per application, before any
    /// provider of the configurable module is created. An error aborts the creation of the application.
    fn create(imports: Self::Imports) -> impl Future<Output = Result<Self::Options>> + Send;
}

/// The module that holds the options of `O` (`MODULE_OPTIONS_TOKEN`). A configurable module imports it and reads
/// `Arc<O::Options>` from it. Imports `O::Imports`; exports `O::Options`.
pub struct OptionsModule<O: ModuleOptions> {
    options: Arc<O::Options>,
    marker: PhantomData<fn() -> O>,
}

// Without this, rustc suggests this impl in unrelated errors about modules and exports.
#[diagnostic::do_not_recommend]
impl<O: ModuleOptions> Module for OptionsModule<O> {
    type Imports = O::Imports;

    /// Builds the options with `O::create`. Fails with its error.
    async fn create(imports: O::Imports) -> Result<Self> {
        let options = O::create(imports).await?;
        Ok(Self {
            options: Arc::new(options),
            marker: PhantomData,
        })
    }
}

// Without this, rustc suggests this impl in unrelated errors about modules and exports.
#[diagnostic::do_not_recommend]
impl<O: ModuleOptions> Export<O::Options> for OptionsModule<O> {
    /// Returns the shared options.
    fn export(&self) -> Arc<O::Options> {
        self.options.clone()
    }
}
