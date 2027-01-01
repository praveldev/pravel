//! Modules, execution pipeline, lifecycle and application factory of pravel.
//!
//! This crate corresponds to `@nestjs/core`. It does not name any HTTP library: a platform crate
//! implements [`HttpAdapter`].

use std::{
    collections::BTreeSet,
    sync::{Mutex, PoisonError},
};

#[doc(hidden)]
pub mod __private;
mod adapter;
mod app;
#[cfg(doctest)]
mod compile_errors;
mod compiler;
mod connected;
mod controller;
mod decorators;
mod describe;
#[cfg(test)]
mod describe_tests;
mod discovery;
#[cfg(test)]
mod dynamic_tests;
mod error;
mod factory;
mod global;
#[cfg(test)]
mod global_tests;
mod graph;
mod handler;
mod injector;
mod middleware;
mod module;
mod module_builder;
mod options;
#[cfg(feature = "__testing")]
#[doc(hidden)]
pub mod overrides;
mod params;
mod path;
mod pipeline;
mod reflector;
mod request_scope;
#[cfg(test)]
mod request_scope_tests;
mod route;
mod router_module;
#[cfg(test)]
mod routing_tests;
mod servers;
mod shutdown;
mod start;
#[cfg(test)]
mod test_log;
mod versioning;
#[cfg(doctest)]
mod wiring_errors;
#[cfg(test)]
mod wiring_tests;

pub use adapter::{
    CompiledRoute, HttpAdapter, HttpRoutes, HttpsOptions, NotFoundHandler, ServeOptions,
};
pub use app::{App, ApplicationContext};
pub use connected::{
    CompiledHandler, ConnectedServer, GlobalEnhancers, HandlerRegistry, NoHttp, RunningServer,
};
pub use controller::{Controller, ControllerBuilder};
pub use decorators::Decorators;
pub use describe::{
    DescribedBy, HandlerTypes, ParamInfo, RouteDescription, TypeDescription, TypeRef, Typed,
};
pub use discovery::{Discoverable, Discovered};
pub use error::AppError;
pub use factory::Factory;
pub use global::{Global, ImportGlobal, ViaGlobal, global};
pub use handler::Handler;
pub use injector::{
    DependencyList, Import, Injectable, Injected, Own, ProviderCell, Resolve, ResolveAll,
    ResolveFrom, dependency_depth, inject,
};
pub use middleware::{MiddlewareBinding, RouteInfo};
pub use module::{Export, Module, ModuleDepth, ModuleImports, ModuleLoader, module_depth};
pub use module_builder::ModuleBuilder;
pub use options::{ModuleOptions, OptionsModule};
pub use params::{
    Arg, Chain, ContextArg, CustomArg, Identity, ParamSource, ParamSources, TypedArg, body,
    body_field, context, custom, custom_typed, header, param, payload, payload_field, query,
    query_all,
};
pub use pipeline::{GuardRejection, Pipeline, RoutePipes};
pub use reflector::{MetadataTarget, Reflector};
pub use request_scope::{RequestProvider, RequestScoped, RequestScopedArg, request_scoped};
pub use route::{HttpTrigger, Route, RouteBuilder, RouteTrigger, TransportTrigger};
pub use router_module::{RouteTree, RouterModule, Routes};
pub use shutdown::{ListenAddress, ShutdownHandle};
pub use start::run;
pub use versioning::{VERSION_NEUTRAL, Version, VersioningOptions};

/// Returns the name of a type or function without its module path and generic arguments, as `getClass().name` is in
/// NestJS. A closure has no name and gives `{{closure}}`.
fn short_type_name<T: ?Sized>() -> &'static str {
    last_segment(std::any::type_name::<T>())
}

/// Returns the last `::` segment outside `<...>` that is not empty, or everything when there is none.
fn last_segment(full: &str) -> &str {
    let mut last = full;
    let mut depth = 0_usize;
    let mut start = 0;
    let mut previous = ' ';
    let end = std::iter::once((full.len(), ':'));
    for (index, c) in full.char_indices().chain(end) {
        // The `>` of `->` does not close a bracket.
        let closes = c == '>' && previous != '-';
        if depth == 0 && matches!(c, ':' | '<') {
            last = full
                .get(start..index)
                .filter(|segment| !segment.is_empty())
                .unwrap_or(last);
        }
        match c {
            '<' => depth += 1,
            _ if closes => depth = depth.saturating_sub(1),
            _ => {}
        }
        if closes || c == ':' {
            start = index + c.len_utf8();
        }
        previous = c;
    }
    last
}

/// Names already leaked by [`module_name`], so that a name is stored once however often it is asked for.
static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());

/// Returns the name of a module with its generic arguments, shortened the same way: `DbModule<MainDb>`, so that two
/// instances of a generic module can be told apart in errors and logs.
///
/// A name that is the end of the full name is borrowed from it; any other is stored once for the whole run.
fn module_name<T: ?Sized>() -> &'static str {
    let full = std::any::type_name::<T>();
    let short = shortened(full);
    let tail = full
        .len()
        .checked_sub(short.len())
        .and_then(|start| full.get(start..))
        .filter(|tail| *tail == short);
    if let Some(tail) = tail {
        return tail;
    }
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = names.get(short.as_str()) {
        return known;
    }
    let stored: &'static str = Box::leak(short.into_boxed_str());
    names.insert(stored);
    stored
}

/// Drops the module path of every type in `full` and, after a `::`, everything before it that is not a path:
/// `app::G<a::B>::run` gives `run`, and `app::G<a::B>` gives `G<B>`.
fn shortened(full: &str) -> String {
    let mut short = String::with_capacity(full.len());
    // Where the path being written starts in `short`, for each level of `<...>`.
    let mut starts = vec![0_usize];
    let mut previous = ' ';
    let mut chars = full.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ':' if chars.peek() == Some(&':') => {
                chars.next();
                short.truncate(starts.last().copied().unwrap_or(0));
            }
            '<' => {
                short.push(c);
                starts.push(short.len());
            }
            // The `>` of `->` does not close a bracket.
            '>' if previous != '-' => {
                short.push(c);
                if starts.len() > 1 {
                    starts.pop();
                }
            }
            ',' | ' ' | '(' | ')' | '[' | ']' | ';' | '&' | '*' => {
                short.push(c);
                if let Some(start) = starts.last_mut() {
                    *start = short.len();
                }
            }
            _ => short.push(c),
        }
        previous = c;
    }
    short
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names lose their module path and generic arguments, however deeply those are nested.
    #[test]
    fn short_names() {
        for (full, short) in [
            ("app::cats::CatsController", "CatsController"),
            ("app::CatsController::find_one", "find_one"),
            ("app::G<alloc::string::String>", "G"),
            ("app::G<alloc::string::String>::find_one", "find_one"),
            ("app::G<fn() -> u8>", "G"),
            ("app::G<fn(a::B<c::D>) -> e::F<g::H>>::run", "run"),
            ("<app::G<a::B> as app::Trait<c::D>>::run", "run"),
            ("app::run<a::B>", "run"),
            ("app::G<a::B>::routes::{{closure}}", "{{closure}}"),
            ("u8", "u8"),
            ("", ""),
        ] {
            assert_eq!(last_segment(full), short, "{full}");
        }
        assert_eq!(short_type_name::<Vec<fn() -> AppError>>(), "Vec");
    }

    /// Module names lose their module paths but keep their generic arguments, shortened the same way.
    #[test]
    fn module_names() {
        for (full, short) in [
            ("app::cats::CatsModule", "CatsModule"),
            ("app::G<alloc::string::String>", "G<String>"),
            ("app::DbModule<app::MainDb>", "DbModule<MainDb>"),
            ("app::M<a::A, b::B<c::C>>", "M<A, B<C>>"),
            ("app::G<fn() -> u8>", "G<fn() -> u8>"),
            ("app::G<dyn a::Clock, &a::B>", "G<dyn Clock, &B>"),
            ("app::G<a::B>::run", "run"),
            ("u8", "u8"),
            ("", ""),
        ] {
            assert_eq!(shortened(full), short, "{full}");
        }
    }

    /// A module with generic arguments is named with them, and asking twice gives the same stored text.
    #[test]
    fn names_of_generic_modules() {
        struct Marker;
        struct Db<O>(std::marker::PhantomData<O>);
        assert_eq!(module_name::<Db<Marker>>(), "Db<Marker>");
        assert_eq!(module_name::<Db<u8>>(), "Db<u8>");
        let (first, second) = (module_name::<Db<Marker>>(), module_name::<Db<Marker>>());
        assert_eq!(first.as_ptr(), second.as_ptr());
        assert_eq!(module_name::<Marker>(), "Marker");
        assert_eq!(short_type_name::<Db<Marker>>(), "Db");
    }
}
