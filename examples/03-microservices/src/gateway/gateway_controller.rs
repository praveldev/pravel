//! The HTTP routes of the gateway.

use pravel::prelude::*;
use serde_json::json;

use super::{ClientErrorFilter, Math};
use crate::math::Calculation;

/// Answers HTTP by asking the math service. In NestJS it takes `@Inject('MATH') private math: ClientProxy`.
#[controller]
#[use_filters(ClientErrorFilter)]
impl GatewayController {
    fn constructor(math: ClientProxy<Math>);

    /// Returns `a + b`, computed by the service, then tells the service that the calculation is done.
    #[get("sum/:a/:b")]
    pub async fn sum(a: i64, b: i64) -> Result<i64> {
        let result: i64 = self.math.send(json!({ "cmd": "sum" }), [a, b]).await?;
        let calculation = Calculation {
            operation: "sum".to_owned(),
            result,
        };
        // An event is not answered: a failure to send it must not fail the request.
        if let Err(error) = self.math.emit("calculation_done", calculation).await {
            tracing::warn!("the calculation could not be reported: {error}");
        }
        Ok(result)
    }

    /// Returns `a / b`. The service refuses a divisor of 0, and the filter turns its error into a 400.
    #[get("divide/:a/:b")]
    pub async fn divide(a: i64, b: i64) -> Result<i64> {
        let data = json!({ "dividend": a, "divisor": b });
        Ok(self.math.send(json!({ "cmd": "divide" }), data).await?)
    }

    /// Returns the calculations that the service has been told about.
    #[get("history")]
    pub async fn history() -> Result<Vec<Calculation>> {
        Ok(self.math.send("history", ()).await?)
    }
}
