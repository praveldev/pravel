//! The builder of a testing module and the overrides it collects.

use std::{fmt, future::Future, marker::PhantomData, sync::Arc};

use pravel_common::{CanActivate, ExceptionFilter, Interceptor, PipeTransform, Value};
use pravel_core::{AppError, Module, module_depth, overrides::Overrides};

use crate::TestingModule;

/// Creates testing modules (`Test`).
pub struct Test;

impl Test {
    /// Starts a testing module with `M` as its root (`Test.createTestingModule`).
    ///
    /// `M` is a module of the application, or one declared in the test. `compile` creates it.
    pub fn create_testing_module<M: Module>() -> TestingModuleBuilder<M> {
        // Does not compile when modules, or providers of a generic module, form a cycle.
        let _ = const { module_depth::<M>() };
        TestingModuleBuilder {
            overrides: Overrides::default(),
            root: PhantomData,
        }
    }
}

/// Collects the overrides of a test (`TestingModuleBuilder`).
#[must_use = "call `compile` to create the modules"]
pub struct TestingModuleBuilder<M> {
    overrides: Overrides,
    root: PhantomData<fn() -> M>,
}

impl<M: Module> TestingModuleBuilder<M> {
    /// Replaces the provider `T` in every module that declares it (`overrideProvider`). `T` is what stands in
    /// `provide:`, so for `{ provide: dyn Clock, use_class: SystemClock }` it is `dyn Clock`.
    pub fn override_provider<T: ?Sized + Send + Sync + 'static>(self) -> OverrideProvider<M, T> {
        OverrideProvider {
            builder: self,
            replaced: PhantomData,
        }
    }

    /// Replaces the guard `G` wherever a module or controller uses it (`overrideGuard`), also as `APP_GUARD`.
    pub fn override_guard<G: CanActivate>(self) -> OverrideGuard<M, G> {
        OverrideGuard {
            builder: self,
            replaced: PhantomData,
        }
    }

    /// Replaces the interceptor `I` wherever a module or controller uses it (`overrideInterceptor`).
    pub fn override_interceptor<I: Interceptor>(self) -> OverrideInterceptor<M, I> {
        OverrideInterceptor {
            builder: self,
            replaced: PhantomData,
        }
    }

    /// Replaces the pipe `P` of `use_pipes` and `APP_PIPE` (`overridePipe`). Pipes of a single parameter stay.
    pub fn override_pipe<P: PipeTransform<Value, Output = Value>>(self) -> OverridePipe<M, P> {
        OverridePipe {
            builder: self,
            replaced: PhantomData,
        }
    }

    /// Replaces the exception filter `F` wherever a module or controller uses it (`overrideFilter`).
    pub fn override_filter<F: ExceptionFilter>(self) -> OverrideFilter<M, F> {
        OverrideFilter {
            builder: self,
            replaced: PhantomData,
        }
    }

    /// Creates every module with the overrides (`compile`). Runs no lifecycle hook.
    /// Fails when a module fails to build, or when an override replaced nothing.
    pub async fn compile(self) -> Result<TestingModule<M>, AppError> {
        let compiled = pravel_core::overrides::compile::<M>(self.overrides).await?;
        Ok(TestingModule::new(compiled))
    }
}

/// Says what replaces a provider.
#[must_use = "say what replaces the provider, with `use_value` or `use_factory`"]
pub struct OverrideProvider<M, T: ?Sized> {
    builder: TestingModuleBuilder<M>,
    replaced: PhantomData<fn() -> Box<T>>,
}

impl<M: Module, T: ?Sized + Send + Sync + 'static> OverrideProvider<M, T> {
    /// Uses this instance in every module (`useValue`). Keep a clone of the `Arc` to look into a fake later.
    pub fn use_value(mut self, value: Arc<T>) -> TestingModuleBuilder<M> {
        self.builder.overrides.provider::<T, _, _>(move || {
            let value = Arc::clone(&value);
            std::future::ready(Ok(value))
        });
        self.builder
    }

    /// Calls `factory` once for each module that declares the provider (`useFactory`). An error fails `compile`.
    pub fn use_factory<F, Fut>(mut self, factory: F) -> TestingModuleBuilder<M>
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = pravel_common::Result<Arc<T>>> + Send + 'static,
    {
        self.builder.overrides.provider::<T, F, Fut>(factory);
        self.builder
    }
}

/// Says what replaces a guard.
#[must_use = "say what replaces the guard, with `use_value`"]
pub struct OverrideGuard<M, G> {
    builder: TestingModuleBuilder<M>,
    replaced: PhantomData<fn() -> G>,
}

impl<M: Module, G: CanActivate> OverrideGuard<M, G> {
    /// Uses this guard instead (`useValue`). It may have any type.
    pub fn use_value<R: CanActivate>(mut self, guard: R) -> TestingModuleBuilder<M> {
        self.builder.overrides.guard::<G>(guard);
        self.builder
    }
}

/// Says what replaces an interceptor.
#[must_use = "say what replaces the interceptor, with `use_value`"]
pub struct OverrideInterceptor<M, I> {
    builder: TestingModuleBuilder<M>,
    replaced: PhantomData<fn() -> I>,
}

impl<M: Module, I: Interceptor> OverrideInterceptor<M, I> {
    /// Uses this interceptor instead (`useValue`). It may have any type.
    pub fn use_value<R: Interceptor>(mut self, interceptor: R) -> TestingModuleBuilder<M> {
        self.builder.overrides.interceptor::<I>(interceptor);
        self.builder
    }
}

/// Says what replaces a pipe.
#[must_use = "say what replaces the pipe, with `use_value`"]
pub struct OverridePipe<M, P> {
    builder: TestingModuleBuilder<M>,
    replaced: PhantomData<fn() -> P>,
}

impl<M: Module, P: PipeTransform<Value, Output = Value>> OverridePipe<M, P> {
    /// Uses this pipe instead (`useValue`). It may have any type.
    pub fn use_value<R: PipeTransform<Value, Output = Value>>(
        mut self,
        pipe: R,
    ) -> TestingModuleBuilder<M> {
        self.builder.overrides.pipe::<P>(pipe);
        self.builder
    }
}

/// Says what replaces an exception filter.
#[must_use = "say what replaces the filter, with `use_value`"]
pub struct OverrideFilter<M, F> {
    builder: TestingModuleBuilder<M>,
    replaced: PhantomData<fn() -> F>,
}

impl<M: Module, F: ExceptionFilter> OverrideFilter<M, F> {
    /// Uses this filter instead (`useValue`). It may have any type.
    pub fn use_value<R: ExceptionFilter>(mut self, filter: R) -> TestingModuleBuilder<M> {
        self.builder.overrides.filter::<F>(filter);
        self.builder
    }
}

impl<M> fmt::Debug for TestingModuleBuilder<M> {
    /// Writes the name of the type only; the parameters need not be `Debug`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TestingModuleBuilder")
            .finish_non_exhaustive()
    }
}

impl<M, T: ?Sized> fmt::Debug for OverrideProvider<M, T> {
    /// Writes the name of the type only; the parameters need not be `Debug`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OverrideProvider").finish_non_exhaustive()
    }
}

impl<M, G> fmt::Debug for OverrideGuard<M, G> {
    /// Writes the name of the type only; the parameters need not be `Debug`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OverrideGuard").finish_non_exhaustive()
    }
}

impl<M, I> fmt::Debug for OverrideInterceptor<M, I> {
    /// Writes the name of the type only; the parameters need not be `Debug`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OverrideInterceptor")
            .finish_non_exhaustive()
    }
}

impl<M, P> fmt::Debug for OverridePipe<M, P> {
    /// Writes the name of the type only; the parameters need not be `Debug`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OverridePipe").finish_non_exhaustive()
    }
}

impl<M, F> fmt::Debug for OverrideFilter<M, F> {
    /// Writes the name of the type only; the parameters need not be `Debug`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OverrideFilter").finish_non_exhaustive()
    }
}
