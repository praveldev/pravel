//! A time limit for every request.

use std::time::Duration;

use pravel::prelude::*;
use tokio::time::timeout;

/// How long a request may take, including the time its body needs to arrive.
const LIMIT: Duration = Duration::from_secs(10);

/// Gives each request 10 seconds.
#[injectable]
impl Interceptor for TimeoutInterceptor {
    /// Runs the handler. Fails with 408 when the time is up: the handler is dropped where it waits, and an open
    /// transaction rolls back.
    async fn intercept(_ctx: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        match timeout(LIMIT, next.handle()).await {
            Ok(reply) => reply,
            Err(_) => Err(RequestTimeoutException::new("The request took too long").into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::future::pending;

    use pravel_testing::{Test, request};

    use super::*;

    /// Serves a route that never answers.
    #[controller("slow")]
    #[use_interceptors(TimeoutInterceptor)]
    impl SlowController {
        /// Waits for ever.
        #[get]
        pub async fn slow() {
            pending().await
        }
    }

    /// Owns the slow route.
    #[module(controllers = [SlowController])]
    pub struct SlowModule;

    /// E15: a handler that never answers gives 408. The clock is paused, so the test takes no time.
    #[tokio::test(start_paused = true)]
    async fn e15_slow_handler_is_a_408() {
        let module = Test::create_testing_module::<SlowModule>()
            .compile()
            .await
            .unwrap();
        let mut app = module.create_application();
        app.init().await.unwrap();
        let started = tokio::time::Instant::now();
        let response = request(&app).get("/slow").send().await.unwrap();
        assert_eq!(response.status, StatusCode::REQUEST_TIMEOUT);
        assert_eq!(started.elapsed().as_secs(), LIMIT.as_secs());
        app.close().await.unwrap();
    }
}
