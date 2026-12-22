//! A slow computation whose result is cached by key (`cacheManager.wrap`).

use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use pravel::prelude::*;
use pravel_cache::Cache;

/// Computes prices.
pub struct ItemsService {
    cache: Arc<Cache>,
    computed: AtomicU32,
}

#[injectable]
impl ItemsService {
    /// Takes the cache.
    pub fn new(cache: Arc<Cache>) -> Self {
        Self {
            cache,
            computed: AtomicU32::new(0),
        }
    }

    /// Returns the price, computing it at most once a minute. Fails when the computation does.
    pub async fn price(&self, id: u32) -> Result<u32> {
        let key = format!("price:{id}");
        let minute = Some(Duration::from_secs(60));
        self.cache
            .wrap(&key, minute, || async {
                self.computed.fetch_add(1, Ordering::SeqCst);
                Ok::<_, pravel::Exception>(id * 100)
            })
            .await
    }

    /// Returns how many prices were computed.
    pub fn computed(&self) -> u32 {
        self.computed.load(Ordering::SeqCst)
    }
}
