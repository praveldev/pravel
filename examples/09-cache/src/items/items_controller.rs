//! HTTP routes of the items.

use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use pravel::prelude::*;
use pravel_cache::{CacheInterceptor, cache_ttl};

use super::ItemsService;

/// Serves `/items`.
pub struct ItemsController {
    items: Arc<ItemsService>,
    served: AtomicU32,
}

#[controller("items")]
impl ItemsController {
    /// Takes the service.
    pub fn new(items: Arc<ItemsService>) -> Self {
        Self {
            items,
            served: AtomicU32::new(0),
        }
    }

    /// Returns how many times the handler ran. The answer of this route is cached for five seconds.
    #[get]
    #[use_interceptors(CacheInterceptor)]
    #[apply(cache_ttl(Duration::from_secs(5)))]
    pub fn find_all(&self) -> String {
        let run = self.served.fetch_add(1, Ordering::SeqCst) + 1;
        format!("list made by run {run}")
    }

    /// Returns a price from the cache of values.
    #[get(":id/price")]
    pub async fn price(&self, id: u32) -> Result<u32> {
        self.items.price(id).await
    }
}
