//! Who the request works for (`@Injectable({ scope: Scope.REQUEST })`).

use std::sync::atomic::{AtomicU64, Ordering};

use pravel::prelude::*;

/// Numbers the instances, to show that each request has its own.
static CREATED: AtomicU64 = AtomicU64::new(0);

/// The tenant of one request.
pub struct Tenant {
    /// The `x-tenant` header.
    pub name: String,
    /// Which instance this is.
    pub instance: u64,
}

#[injectable(scope = REQUEST)]
impl Tenant {
    /// Reads the header from the request (`@Inject(REQUEST)`). Fails with 400 without it.
    pub async fn new(#[context] ctx: &ExecutionContext) -> Result<Self> {
        let request = ctx.switch_to_http()?.get_request();
        let name = request.headers().get("x-tenant");
        let name = name
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| BadRequestException::new("x-tenant is missing"))?;
        Ok(Self {
            name: name.to_owned(),
            instance: CREATED.fetch_add(1, Ordering::SeqCst) + 1,
        })
    }
}
