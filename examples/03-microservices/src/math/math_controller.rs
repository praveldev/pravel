//! The message and event handlers of the service.

use pravel::prelude::*;
use serde_json::json;

use super::{Calculation, DivideDto, History, MathService};

/// Serves the math messages. In NestJS this is a `@Controller()` with `@MessagePattern` methods.
#[controller]
impl MathController {
    fn constructor(math: MathService, history: History);

    /// Adds numbers. Request `{"cmd":"sum"}`, answer: the sum.
    #[message_pattern(json!({ "cmd": "sum" }))]
    pub async fn sum(#[payload] numbers: Vec<i64>) -> Result<i64> {
        Ok(self.math.sum(&numbers))
    }

    /// Divides two numbers. Fails with an `RpcException` that the caller can read, when the divisor is 0.
    #[message_pattern(json!({ "cmd": "divide" }))]
    pub async fn divide(#[payload] dto: DivideDto) -> Result<i64> {
        match self.math.divide(dto.dividend, dto.divisor) {
            Some(quotient) => Ok(quotient),
            None => Err(RpcException::new(json!({
                "code": "DIVISION_BY_ZERO",
                "message": format!("cannot divide {} by {}", dto.dividend, dto.divisor),
            }))
            .into()),
        }
    }

    /// Notes a finished calculation. An event has no answer, so the caller never waits for this.
    #[event_pattern("calculation_done")]
    pub async fn calculation_done(
        #[payload] calculation: Calculation,
        #[ctx] context: TcpContext,
    ) -> Result<()> {
        tracing::info!(pattern = context.get_pattern(), peer = %context.peer_address(), "calculation noted");
        self.history.record(calculation);
        Ok(())
    }

    /// Returns every calculation noted so far.
    #[message_pattern("history")]
    pub async fn history() -> Result<Vec<Calculation>> {
        Ok(self.history.all())
    }
}
