//! Module paths (`RouterModule.register`): a path in front of the controllers of a module.

use std::{any::TypeId, collections::HashSet, marker::PhantomData, sync::Arc};

use pravel_common::Result;

use crate::{AppError, Module, ModuleBuilder, module_name};

/// A tree of module paths (`Routes`).
pub struct RouteTree {
    path: String,
    module: TypeId,
    name: &'static str,
    children: Vec<RouteTree>,
}

impl RouteTree {
    /// Gives the controllers of module `M` the path `path` (`{ path, module }`).
    pub fn new<M: Module>(path: &str) -> Self {
        Self {
            path: path.to_owned(),
            module: TypeId::of::<M>(),
            name: module_name::<M>(),
            children: Vec::new(),
        }
    }

    /// Nests modules below this path (`children`).
    pub fn children(mut self, children: impl IntoIterator<Item = RouteTree>) -> Self {
        self.children.extend(children);
        self
    }

    /// Appends the module of this node and of every descendant, with its full path, parents first.
    fn flatten(&self, parent: &str, out: &mut Vec<(TypeId, &'static str, String)>) {
        let path = format!("{parent}/{}", self.path);
        out.push((self.module, self.name, path.clone()));
        for child in &self.children {
            child.flatten(&path, out);
        }
    }
}

/// The routes of a `RouterModule`, written by the application.
pub trait Routes: Send + Sync + 'static {
    /// Returns the tree. Called once at startup.
    fn routes() -> Vec<RouteTree>;
}

/// Adds paths to the controllers of other modules (`RouterModule.register`). Import it like any module:
/// `imports = [RouterModule<AppRoutes>]`.
pub struct RouterModule<R: Routes>(PhantomData<fn() -> R>);

// Without this, rustc suggests this impl in unrelated errors about modules and exports.
#[diagnostic::do_not_recommend]
impl<R: Routes> Module for RouterModule<R> {
    type Imports = ();

    /// Stores nothing; the paths are applied at `init`.
    async fn create((): ()) -> Result<Self> {
        Ok(Self(PhantomData))
    }

    /// Records the tree on the module builder.
    fn configure(self: &Arc<Self>, module: &mut ModuleBuilder) {
        module.route_trees.extend(R::routes());
    }
}

/// Returns the path of each module, in the order of `modules`: empty for a module that is not in a tree. Fails with
/// `InvalidRoute` when a tree names a module twice or one the application does not have.
pub(crate) fn module_paths(modules: &[ModuleBuilder]) -> Result<Vec<String>, AppError> {
    let mut flat = Vec::new();
    for tree in modules.iter().flat_map(|module| &module.route_trees) {
        tree.flatten("", &mut flat);
    }
    let mut paths = vec![String::new(); modules.len()];
    let mut named = HashSet::new();
    for (id, name, path) in flat {
        if !named.insert(id) {
            let reason = format!("module `{name}` appears twice in the route tree");
            return Err(AppError::InvalidRoute { path, reason });
        }
        let position = modules.iter().position(|module| module.type_id() == id);
        let Some(slot) = position.and_then(|index| paths.get_mut(index)) else {
            let reason = format!("module `{name}` is in the route tree but not in the application");
            return Err(AppError::InvalidRoute { path, reason });
        };
        *slot = path;
    }
    Ok(paths)
}
