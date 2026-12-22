//! A singleton. It is given the tenant; it does not hold it, because nothing becomes request-scoped by itself.

use pravel::prelude::*;

use super::Tenant;

/// Lists cats.
#[injectable]
impl CatsService {
    /// Lists the cats of the tenant.
    pub fn find_all(&self, tenant: &Tenant) -> String {
        format!("cats of {} (instance {})", tenant.name, tenant.instance)
    }
}
