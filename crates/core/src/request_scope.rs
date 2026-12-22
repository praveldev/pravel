//! Request scope: a class created once per request, from singleton dependencies and the context of the request.

use std::{
    future::Future,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use pravel_common::{ExecutionContext, Result};
use tokio::sync::OnceCell;

use crate::{DependencyList, Injectable, ParamSource, RoutePipes};

/// A class created once per request (`@Injectable({ scope: Scope.REQUEST })`). Its dependencies are singletons,
/// or other `RequestProvider`s; it also receives the context of the request (`@Inject(REQUEST)`).
///
/// Lifecycle hooks are not called on it, as in NestJS.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not request-scoped",
    note = "put `#[injectable(scope = REQUEST)]` on its `impl` block, or implement `RequestScoped` for it"
)]
pub trait RequestScoped: Send + Sync + Sized + 'static {
    /// Singleton dependencies: `()` or a tuple of `Arc<_>`, as for `Injectable`.
    type Dependencies: DependencyList + Clone + Send + Sync;

    /// Creates the instance for the request in `ctx`. An error goes to the exception filters of the route, like an
    /// error of a parameter.
    fn create(
        dependencies: Self::Dependencies,
        ctx: &ExecutionContext,
    ) -> impl Future<Output = Result<Self>> + Send;
}

/// The singleton that creates `T` for each request. List it in `providers`:
/// `providers = [RequestProvider<TenantDb>]`.
pub struct RequestProvider<T: RequestScoped> {
    dependencies: T::Dependencies,
    /// Names the slot of this provider in the host. Two providers of one class, with their own dependencies, have
    /// two slots; an address would be reused after a provider is dropped.
    id: u64,
}

/// Gives each provider its own number.
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

// Without this, rustc suggests this impl in unrelated errors about providers that a module cannot create.
#[diagnostic::do_not_recommend]
impl<T: RequestScoped> Injectable for RequestProvider<T> {
    type Dependencies = T::Dependencies;

    /// Keeps the dependencies. Never fails.
    async fn inject(dependencies: T::Dependencies) -> Result<Self> {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        Ok(Self { dependencies, id })
    }
}

impl<T: RequestScoped> RequestProvider<T> {
    /// Returns the instance of the current request, creating it on first use in this request. Concurrent callers
    /// create it once. Fails with the error of `T::create`; a failed creation is not cached, so a later caller in
    /// the same request tries again. After the pipeline is done the instance is created for this call only and not
    /// kept, so a stream or a task that holds the context does not keep the instance alive through the host.
    pub async fn get(&self, ctx: &ExecutionContext) -> Result<Arc<T>> {
        let create = || async {
            T::create(self.dependencies.clone(), ctx)
                .await
                .map(Arc::new)
        };
        match ctx.scoped_or_insert_with(self.id, OnceCell::<Arc<T>>::new) {
            Some(slot) => Ok(slot.get_or_try_init(create).await?.clone()),
            None => create().await,
        }
    }
}

/// Handler argument holding the instance of the current request. Created by [`request_scoped()`], or by a module
/// that provides `RequestProvider<T>` and lists `Arc<RequestScopedArg<T>>` among the `Injectables` of the controller.
pub struct RequestScopedArg<T: RequestScoped> {
    provider: Arc<RequestProvider<T>>,
}

// Without this, rustc suggests this impl in unrelated errors about providers that a module cannot create.
#[diagnostic::do_not_recommend]
impl<T: RequestScoped> Injectable for RequestScopedArg<T> {
    type Dependencies = (Arc<RequestProvider<T>>,);

    /// Keeps the provider, which the module resolves like any dependency. Never fails.
    async fn inject((provider,): Self::Dependencies) -> Result<Self> {
        Ok(Self { provider })
    }
}

/// Passes the request's instance of `T` to the handler (constructor injection of a request-scoped provider into a
/// request-scoped controller, in NestJS). No pipe applies. The macro-free form of `#[request_scoped]`.
pub fn request_scoped<T: RequestScoped>(
    provider: Arc<RequestProvider<T>>,
) -> Arc<RequestScopedArg<T>> {
    Arc::new(RequestScopedArg { provider })
}

// Without this, rustc suggests this impl in unrelated errors about handler arguments.
#[diagnostic::do_not_recommend]
impl<T: RequestScoped> ParamSource for Arc<RequestScopedArg<T>> {
    type Output = Arc<T>;

    /// Returns `provider.get(ctx)`. Fails with its error.
    async fn resolve(&self, ctx: &ExecutionContext, _pipes: RoutePipes<'_>) -> Result<Arc<T>> {
        self.provider.get(ctx).await
    }
}
