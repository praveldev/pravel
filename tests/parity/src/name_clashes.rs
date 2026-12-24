//! Correct programs that the macros must accept although a name in them resembles a generated one.
//!
//! They are doctests, because a program that does not compile would take a whole test file with it.
//! The clashes that do compile are in `tests/macro_names.rs`.

/// W12-b: a module may have any name, also the one of the generated type parameter of `Resolve`.
///
/// ```
/// use std::sync::Arc;
/// use pravel::prelude::*;
///
/// #[injectable]
/// struct Clock;
///
/// #[module(providers = [Clock], exports = [Clock])]
/// struct T;
///
/// #[module(imports = [T])]
/// struct AppModule {
///     clock: Arc<Clock>,
/// }
/// ```
mod w12_b_module_named_t {}

/// W14-c: the name of a provider does not affect the user's own fields of the module (`clock`, next to a provider
/// whose snake case name is `field_clock`).
///
/// ```
/// use std::sync::Arc;
/// use pravel::prelude::*;
///
/// #[injectable]
/// struct Clock;
///
/// #[injectable]
/// struct FieldClock;
///
/// #[module(providers = [Clock, FieldClock])]
/// struct AppModule {
///     clock: Arc<Clock>,
/// }
/// ```
mod w14_c_provider_named_like_a_field {}

/// W6-c: the name of a provider does not affect a controller (`HomeInjectables` and `HomeRegister` next to `Home`).
///
/// ```
/// use pravel::prelude::*;
///
/// #[injectable]
/// struct HomeInjectables;
///
/// #[injectable]
/// struct HomeRegister;
///
/// #[injectable]
/// struct Home;
///
/// #[controller]
/// impl Home {}
///
/// #[module(providers = [HomeInjectables, HomeRegister], controllers = [Home])]
/// struct AppModule;
/// ```
mod w6_c_provider_named_like_a_controller {}

/// K3-c: a route returns a plain value although a trait of the user gives every type a method `into_result`.
///
/// ```
/// use pravel::prelude::*;
///
/// /// Extension trait, as found in the prelude of an application.
/// trait IntoResult: Sized {
///     /// Wraps the value.
///     fn into_result(self) -> std::result::Result<Self, ()> {
///         Ok(self)
///     }
/// }
/// impl<T> IntoResult for T {}
///
/// #[injectable]
/// struct Home;
///
/// #[controller]
/// impl Home {
///     #[get]
///     fn index(&self) -> u8 {
///         1
///     }
/// }
/// ```
mod k3_c_extension_trait_with_into_result {}

/// G3-g: a pipe class may be called `Arg_0`, like the variable of the first argument.
///
/// ```
/// # #![allow(non_camel_case_types)]
/// use pravel::{ArgumentMetadata, Value, prelude::*};
///
/// #[injectable]
/// struct Arg_0;
///
/// impl PipeTransform for Arg_0 {
///     type Output = Value;
///
///     async fn transform(&self, value: Value, _: &ArgumentMetadata) -> Result<Value> {
///         Ok(value)
///     }
/// }
///
/// #[injectable]
/// struct Home;
///
/// #[controller]
/// impl Home {
///     #[get]
///     fn index(&self, #[query("a", Arg_0)] a: Value, #[query("b", Arg_0)] _b: Value) -> Value {
///         a
///     }
/// }
/// ```
mod g3_g_pipe_named_like_an_argument {}

/// G3-h: a type of the user may be called `Sized`, next to a module that takes a provider from an import.
///
/// ```
/// use std::sync::Arc;
/// use pravel::prelude::*;
///
/// struct Sized;
///
/// #[injectable]
/// struct Clock;
///
/// #[module(providers = [Clock], exports = [Clock])]
/// struct BaseModule;
///
/// #[module(imports = [BaseModule])]
/// struct AppModule {
///     clock: Arc<Clock>,
/// }
/// ```
mod g3_h_type_named_sized {}
