//! The created modules and the order in which their lifecycle hooks run.

use std::{cmp::Reverse, future::Future, time::Duration};

use pravel_common::{Exception, ShutdownSignal};

use crate::{
    AppError, ConnectedServer, ModuleBuilder, discovery, module_builder::Phase,
    shutdown::StopRequest,
};

/// Every module of an application, with the order of its lifecycle hooks.
pub(crate) struct ModuleGraph {
    /// Modules in pre-order from the root, which is the order of controllers and global components.
    modules: Vec<ModuleBuilder>,
    /// Positions in `modules`, imported modules before their importers.
    init_order: Vec<usize>,
    /// Length of the longest import path from the root to each module.
    distances: Vec<usize>,
    closed: bool,
}

impl ModuleGraph {
    /// Creates the graph from modules in pre-order and their importer and imported positions.
    pub(crate) fn new(modules: Vec<ModuleBuilder>, imports: &[(usize, usize)]) -> Self {
        let distances = distances(modules.len(), imports);
        Self {
            init_order: init_order(&distances),
            distances,
            modules,
            closed: false,
        }
    }

    /// Returns the modules in pre-order from the root.
    pub(crate) fn modules(&self) -> &[ModuleBuilder] {
        &self.modules
    }

    /// Tells whether any module connected a server.
    pub(crate) fn has_servers(&mut self) -> bool {
        self.modules.iter_mut().any(ModuleBuilder::has_servers)
    }

    /// Takes the servers that modules connected, in pre-order from the root.
    pub(crate) fn take_servers(&mut self) -> Vec<Box<dyn ConnectedServer>> {
        self.modules
            .iter_mut()
            .flat_map(ModuleBuilder::take_servers)
            .collect()
    }

    /// Returns the length of the longest import path from the root to each module, in pre-order.
    pub(crate) fn distances(&self) -> &[usize] {
        &self.distances
    }

    /// Reports whether the shutdown hooks have run or are running.
    pub(crate) fn is_closed(&self) -> bool {
        self.closed
    }

    /// Runs `on_module_init`, then `on_application_bootstrap`, for all modules. Stops at the first error.
    /// A stop request skips the hooks not started yet, which is not an error; the running one may finish within
    /// `grace`, then it is dropped.
    pub(crate) async fn run_init_hooks(
        &self,
        stop: &mut StopRequest,
        grace: Option<Duration>,
    ) -> Result<(), AppError> {
        let in_order: Vec<&ModuleBuilder> = self.in_init_order().collect();
        discovery::deliver(&in_order)?;
        for phase in [Phase::ModuleInit, Phase::ApplicationBootstrap] {
            for module in self.in_init_order() {
                for hook in module.init_hooks(phase) {
                    if stop.is_received().await {
                        return Ok(());
                    }
                    let mut running = hook(None);
                    let result = tokio::select! {
                        biased;
                        result = &mut running => Some(result),
                        () = stop.received() => within(grace, running).await,
                    };
                    match result {
                        Some(result) => {
                            result.map_err(|source| hook_error(phase, module, source))?;
                        }
                        None => tracing::warn!(
                            "`{}` of module `{}` did not finish in time after a stop request; it was dropped",
                            phase.hook_name(),
                            module.name()
                        ),
                    }
                }
            }
        }
        Ok(())
    }

    /// Runs the shutdown hooks in reverse init order, with `drain` before the last phase. The hooks run at
    /// most once; `drain` always runs. Errors are logged, and the first one is returned at the end.
    pub(crate) async fn shutdown(
        &mut self,
        signal: Option<ShutdownSignal>,
        drain: impl Future<Output = ()> + Send,
    ) -> Result<(), AppError> {
        if std::mem::replace(&mut self.closed, true) {
            drain.await;
            return Ok(());
        }
        let mut result = Ok(());
        for phase in [Phase::ModuleDestroy, Phase::BeforeShutdown] {
            result = result.and(self.run_shutdown_phase(phase, signal).await);
        }
        drain.await;
        let last = self.run_shutdown_phase(Phase::ApplicationShutdown, signal);
        result.and(last.await)
    }

    /// Runs one shutdown phase for all modules. Logs every error and returns the first.
    async fn run_shutdown_phase(
        &self,
        phase: Phase,
        signal: Option<ShutdownSignal>,
    ) -> Result<(), AppError> {
        let mut result = Ok(());
        for module in self.in_init_order().rev() {
            for hook in module.shutdown_hooks(phase) {
                if let Err(source) = hook(signal).await {
                    let error = hook_error(phase, module, source);
                    tracing::error!("{error}");
                    result = result.and(Err(error));
                }
            }
        }
        result
    }

    /// Iterates over the modules, imported ones first.
    fn in_init_order(&self) -> impl DoubleEndedIterator<Item = &ModuleBuilder> {
        self.init_order
            .iter()
            .filter_map(|position| self.modules.get(*position))
    }
}

/// Waits for a future, at most for `limit` when there is one. Returns `None` when the time is up.
async fn within<T>(limit: Option<Duration>, future: impl Future<Output = T>) -> Option<T> {
    match limit {
        Some(limit) => tokio::time::timeout(limit, future).await.ok(),
        None => Some(future.await),
    }
}

/// Describes a failed hook.
fn hook_error(phase: Phase, module: &ModuleBuilder, source: Exception) -> AppError {
    AppError::Hook {
        hook: phase.hook_name(),
        module: module.name(),
        source,
    }
}

/// Returns the length of the longest import path from the root to each module.
fn distances(count: usize, imports: &[(usize, usize)]) -> Vec<usize> {
    let mut distances = vec![0_usize; count];
    // A path has fewer than `count` steps, so this many rounds settle every distance.
    for _ in 0..count {
        for (importer, imported) in imports {
            let through = distances.get(*importer).map_or(0, |distance| distance + 1);
            if let Some(distance) = distances.get_mut(*imported) {
                *distance = through.max(*distance);
            }
        }
    }
    distances
}

/// Sorts positions by their distance from the root, farthest first. Ties keep their order.
fn init_order(distances: &[usize]) -> Vec<usize> {
    let mut order: Vec<(usize, &usize)> = distances.iter().enumerate().collect();
    order.sort_by_key(|(_, distance)| Reverse(**distance));
    order.into_iter().map(|(position, _)| position).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The longest path decides, whatever the order in which imports were met.
    #[test]
    fn longest_path_wins() {
        // Root 0 imports C 1 and A 2; A imports C.
        assert_eq!(
            init_order(&distances(3, &[(0, 1), (0, 2), (2, 1)])),
            [1, 2, 0]
        );
        // Root 0 imports D 1, which imports E 2, and A 3, which imports B 4, which imports D.
        let imports = [(0, 1), (1, 2), (0, 3), (3, 4), (4, 1)];
        assert_eq!(init_order(&distances(5, &imports)), [2, 1, 4, 3, 0]);
    }

    /// Modules at the same distance keep their pre-order position.
    #[test]
    fn ties_keep_pre_order() {
        // Root 0 imports A 1, which imports C 2, and B 3.
        assert_eq!(
            init_order(&distances(4, &[(0, 1), (1, 2), (0, 3)])),
            [2, 1, 3, 0]
        );
        assert_eq!(init_order(&distances(1, &[])), [0]);
    }
}
