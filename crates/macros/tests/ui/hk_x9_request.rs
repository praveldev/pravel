//! HK-X9: attributes that belong to a request, on a hook and on its parameter.

use pravel::prelude::*;

/// Class.
#[controller("cats")]
impl Cats {
    fn constructor();

    /// A hook.
    #[use_guards(Guard)]
    #[http_code(StatusCode::OK)]
    async fn on_module_init() -> Result<()> {
        Ok(())
    }

    /// A hook.
    async fn on_application_shutdown(#[param("id")] signal: Option<ShutdownSignal>) -> Result<()> {
        Ok(())
    }

}

/// Class.
#[injectable]
impl Database {
    fn constructor();

    /// A hook.
    #[use_guards(Guard)]
    async fn on_module_init() -> Result<()> {
        Ok(())
    }

}

/// Never runs.
fn main() {}
