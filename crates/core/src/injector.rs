//! Creation of providers from the types of their constructor parameters.
//!
//! `#[injectable]` and `#[module]` generate code on top of these items. A hand-written module can call
//! constructors in order instead, or use them to let the compiler find that order.

use std::{any::Any, future::Future, marker::PhantomData, sync::Arc};

use pravel_common::{BoxFuture, Exception, ParseBoolPipe, ParseIntPipe, Result};
use tokio::sync::OnceCell;

use crate::{Identity, Reflector, module::larger};

/// A class the injector can create (`@Injectable()`). `#[injectable]` implements it, and so does `#[controller]` on a
/// block that contains `constructor` or `new`, or whose class is not declared elsewhere.
///
/// With `#[injectable]` on the struct, every field is a dependency and the instance is built from the fields. A `new`
/// defined elsewhere is not called; put the attribute on the `impl` block that contains `new` for that.
///
/// By hand:
///
/// ```
/// # use std::sync::Arc;
/// # use pravel_common::Result;
/// # use pravel_core::Injectable;
/// # struct Database;
/// struct CatsService { database: Arc<Database> }
///
/// impl Injectable for CatsService {
///     type Dependencies = (Arc<Database>,);
///     async fn inject((database,): Self::Dependencies) -> Result<Self> {
///         Ok(Self { database })
///     }
/// }
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be created by a module",
    label = "`{Self}` is not injectable",
    note = "put `#[injectable]` on the struct to inject its fields, or on an `impl` block with `fn constructor(..);` or `fn new(..) -> Self`. A block with neither declares an empty class, unless a class of that name is declared",
    note = "a controller needs it too, unless its `#[controller]` block contains `constructor` or `new`",
    note = "to supply an instance yourself, use `{{ provide: .., use_value: .. }}` or `{{ provide: .., use_factory: .. }}`"
)]
pub trait Injectable: Send + Sync + Sized + 'static {
    /// Constructor parameters: `()` or a tuple of up to 16 [`Injected`] types.
    type Dependencies: DependencyList;

    /// Creates the instance from its dependencies. An error aborts the creation of the application.
    fn inject(dependencies: Self::Dependencies) -> impl Future<Output = Result<Self>> + Send;
}

/// Prevents implementing [`Injected`] and [`DependencyList`] outside this crate.
mod sealed {
    /// Marker implemented for the supported types.
    pub trait Sealed {}
}

/// Type allowed as a constructor parameter: `Arc<T>` of a provider, or [`Reflector`]. Sealed.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be injected",
    label = "not an injectable type",
    note = "take a shared provider, such as `Arc<CatsService>` or `Arc<dyn Clock>`, or `Reflector`",
    note = "create any other value inside `new`, and put `#[injectable]` on the `impl` block that contains `new`"
)]
pub trait Injected: sealed::Sealed + Send + Sized + 'static {}

impl<T: ?Sized> sealed::Sealed for Arc<T> {}
impl<T: ?Sized + Send + Sync + 'static> Injected for Arc<T> {}

impl sealed::Sealed for Reflector {}
impl Injected for Reflector {}

/// Constructor parameters: `()` and tuples of 1 to 16 [`Injected`]. Sealed.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a valid list of constructor parameters",
    note = "use `()` or a tuple of up to 16 types, such as `(Arc<Database>,)`"
)]
pub trait DependencyList: sealed::Sealed + Send + Sized + 'static {}

/// The providers visible inside one module. `#[module]` generates one type implementing it per module.
///
/// `V` tells where the provider comes from: [`Own`] or [`Import`]. It keeps the impls apart and is always inferred.
#[diagnostic::on_unimplemented(
    message = "this module does not provide `{T}`",
    label = "`{T}` is not available here",
    note = "add `{T}` to `providers`, or import a module that exports it",
    note = "pravel's own `Reflector` is taken by value, without `Arc`, and needs no provider"
)]
pub trait Resolve<T: ?Sized + Send + Sync + 'static, V>: Send + Sync {
    /// Length of the longest dependency chain below `T`. Computing it for a cycle does not compile.
    const DEPTH: usize;

    /// Returns the shared provider, creating it on first use. Fails when a constructor or factory fails.
    fn resolve(&self) -> BoxFuture<'_, Result<Arc<T>>>;
}

/// Marks a provider declared by the module itself.
pub enum Own {}

/// Marks a provider exported by the module at position `N` of `imports`.
pub struct Import<const N: usize>;

/// One constructor parameter resolved in the scope `S`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be injected",
    label = "not an injectable type",
    note = "write `Arc<{Self}>` for a shared provider, or use `Reflector`"
)]
pub trait ResolveFrom<S, V>: Injected {
    /// Depth of this parameter.
    const DEPTH: usize;

    /// Resolves the parameter. Fails when its provider cannot be created.
    fn resolve_from(scope: &S) -> impl Future<Output = Result<Self>> + Send;
}

impl<S: Resolve<T, V>, T: ?Sized + Send + Sync + 'static, V> ResolveFrom<S, V> for Arc<T> {
    const DEPTH: usize = <S as Resolve<T, V>>::DEPTH;

    /// Returns the provider of the scope. Fails when it cannot be created.
    fn resolve_from(scope: &S) -> impl Future<Output = Result<Self>> + Send {
        scope.resolve()
    }
}

impl<S: Sync> ResolveFrom<S, ()> for Reflector {
    const DEPTH: usize = 0;

    /// Returns a reflector, which needs no provider.
    async fn resolve_from(_scope: &S) -> Result<Self> {
        Ok(Reflector)
    }
}

/// All constructor parameters resolved in the scope `S`. Implemented for `()` and tuples of 1 to 16.
pub trait ResolveAll<S, V>: DependencyList {
    /// Largest depth among the parameters, 0 when there are none.
    const DEPTH: usize;

    /// Resolves the parameters left to right. Fails with the first error.
    fn resolve_all(scope: &S) -> impl Future<Output = Result<Self>> + Send;
}

/// Creates a `T` from the providers visible in `scope`. Fails when a dependency or the constructor fails.
///
/// Each call creates a new instance; [`ProviderCell`] shares one.
pub async fn inject<T, S, V>(scope: &S) -> Result<T>
where
    T: Injectable,
    T::Dependencies: ResolveAll<S, V>,
    S: Sync,
{
    T::inject(T::Dependencies::resolve_all(scope).await?).await
}

/// Returns the depth of something that needs the parameters `D`: one more than the deepest of them.
pub const fn dependency_depth<D: ResolveAll<S, V>, S: Sync, V>() -> usize {
    1 + D::DEPTH
}

/// Holds one provider of a scope while its module is created.
pub struct ProviderCell<T: ?Sized> {
    /// An `Arc<T>` behind `Any`, so that a token without `Send + Sync` is reported once and not for every holder.
    cell: OnceCell<Box<dyn Any + Send + Sync>>,
    token: PhantomData<fn() -> Box<T>>,
}

impl<T: ?Sized> ProviderCell<T> {
    /// Creates an empty cell.
    pub fn new() -> Self {
        Self {
            cell: OnceCell::new(),
            token: PhantomData,
        }
    }
}

impl<T: ?Sized + Send + Sync + 'static> ProviderCell<T> {
    /// Returns the provider, running `create` first when the cell is empty. Fails when `create` fails.
    ///
    /// A failed or cancelled `create` leaves the cell empty, and the next call runs its own.
    ///
    /// In a test, an override of `T` runs instead of `create`.
    pub async fn get_or_init(
        &self,
        create: impl Future<Output = Result<Arc<T>>> + Send,
    ) -> Result<Arc<T>> {
        let create = async {
            #[cfg(feature = "__testing")]
            let instance = match crate::overrides::provider::<T>() {
                Some(replacement) => replacement.await?,
                None => create.await?,
            };
            #[cfg(feature = "__testing")]
            crate::overrides::record(&instance);
            #[cfg(not(feature = "__testing"))]
            let instance = create.await?;
            Ok(Box::new(instance) as Box<dyn Any + Send + Sync>)
        };
        let shared = self
            .cell
            .get_or_try_init::<Exception, _, _>(|| create)
            .await?;
        shared.downcast_ref::<Arc<T>>().cloned().ok_or_else(|| {
            Exception::from(std::io::Error::other("a provider cell holds another type"))
        })
    }
}

impl<T: ?Sized> Default for ProviderCell<T> {
    /// Creates an empty cell.
    fn default() -> Self {
        Self::new()
    }
}

impl sealed::Sealed for () {}
impl DependencyList for () {}

impl<S: Sync> ResolveAll<S, ()> for () {
    const DEPTH: usize = 0;

    /// Resolves nothing.
    async fn resolve_all(_scope: &S) -> Result<Self> {
        Ok(())
    }
}

/// Implements [`DependencyList`] and [`ResolveAll`] for one tuple size.
macro_rules! impl_dependency_list {
    ($($item:ident $source:ident),+) => {
        impl<$($item),+> sealed::Sealed for ($($item,)+) {}
        impl<$($item: Injected),+> DependencyList for ($($item,)+) {}

        impl<S: Sync, $($item: ResolveFrom<S, $source>, $source),+> ResolveAll<S, ($($source,)+)>
            for ($($item,)+)
        {
            const DEPTH: usize = {
                let depth = 0;
                $(let depth = larger(depth, <$item as ResolveFrom<S, $source>>::DEPTH);)+
                depth
            };

            /// Resolves the parameters left to right. Fails with the first error.
            async fn resolve_all(scope: &S) -> Result<Self> {
                Ok(($($item::resolve_from(scope).await?,)+))
            }
        }
    };
}

impl_dependency_list!(A VA);
impl_dependency_list!(A VA, B VB);
impl_dependency_list!(A VA, B VB, C VC);
impl_dependency_list!(A VA, B VB, C VC, D VD);
impl_dependency_list!(A VA, B VB, C VC, D VD, E VE);
impl_dependency_list!(A VA, B VB, C VC, D VD, E VE, F VF);
impl_dependency_list!(A VA, B VB, C VC, D VD, E VE, F VF, G VG);
impl_dependency_list!(A VA, B VB, C VC, D VD, E VE, F VF, G VG, H VH);
impl_dependency_list!(A VA, B VB, C VC, D VD, E VE, F VF, G VG, H VH, I VI);
impl_dependency_list!(A VA, B VB, C VC, D VD, E VE, F VF, G VG, H VH, I VI, J VJ);
impl_dependency_list!(A VA, B VB, C VC, D VD, E VE, F VF, G VG, H VH, I VI, J VJ, K VK);
impl_dependency_list!(A VA, B VB, C VC, D VD, E VE, F VF, G VG, H VH, I VI, J VJ, K VK, L VL);
impl_dependency_list!(A VA, B VB, C VC, D VD, E VE, F VF, G VG, H VH, I VI, J VJ, K VK, L VL, M VM);
impl_dependency_list!(A VA, B VB, C VC, D VD, E VE, F VF, G VG, H VH, I VI, J VJ, K VK, L VL, M VM, N VN);
impl_dependency_list!(A VA, B VB, C VC, D VD, E VE, F VF, G VG, H VH, I VI, J VJ, K VK, L VL, M VM, N VN, O VO);
impl_dependency_list!(A VA, B VB, C VC, D VD, E VE, F VF, G VG, H VH, I VI, J VJ, K VK, L VL, M VM, N VN, O VO, P VP);

/// Implements [`Injectable`] for pipes without dependencies, so that they can be named as classes.
macro_rules! impl_injectable_pipe {
    ($($pipe:ident)+) => {$(
        impl Injectable for $pipe {
            type Dependencies = ();

            /// Returns the pipe. Never fails.
            async fn inject((): ()) -> Result<Self> {
                Ok($pipe)
            }
        }
    )+};
}

impl_injectable_pipe!(ParseIntPipe ParseBoolPipe Identity);
