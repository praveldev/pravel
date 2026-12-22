//! The complete application of the README: `cargo run -p pravel --example hello`, then `curl localhost:3000/hello/Ann`.

use pravel::prelude::*;

/// A provider.
#[injectable]
impl GreetingService {
    /// Builds the greeting. Fails with 400 when the name is too long.
    pub fn greet(&self, name: &str) -> Result<String> {
        if name.len() > 20 {
            return Err(BadRequestException::new("The name is too long").into());
        }
        Ok(format!("Hello, {name}!"))
    }
}

/// A controller. Its fields are its dependencies.
#[controller("hello")]
impl GreetingController {
    fn constructor(greetings: GreetingService);

    /// Handles `GET /hello/:name`. `name` is in the path, so it is the path parameter. Fails when the service rejects
    /// the name.
    #[get(":name")]
    pub async fn hello(name: String) -> Result<String> {
        self.greetings.greet(&name)
    }
}

/// The root module.
#[module(controllers = [GreetingController], providers = [GreetingService])]
pub struct AppModule;

/// Serves the application on port 3000 until Ctrl+C or SIGTERM.
#[pravel::main]
async fn main() -> Result<(), AppError> {
    let mut app = Factory::create::<AppModule>().await?;
    app.enable_shutdown_hooks();
    app.listen(3000).await
}
