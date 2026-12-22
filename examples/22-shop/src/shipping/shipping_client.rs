//! Talks to the fulfilment service.

use std::time::Duration;

use pravel::prelude::*;

use crate::{
    config::Config,
    messages::{
        COUNTRY_NOT_SERVED, ORDER_PLACED, OrderPlaced, QuoteShipping, ShippingQuote, quote_shipping,
    },
};

/// How long the fulfilment service may take.
const LIMIT: Duration = Duration::from_secs(2);

/// Names the client of the fulfilment service.
pub enum Fulfilment {}

/// Creates the client from the settings. It connects on first use. Never fails.
pub async fn fulfilment_client(config: Arc<Config>) -> Result<ClientProxy<Fulfilment>> {
    let address = config.fulfilment_address;
    let transport = TcpClient::new(address.ip().to_string(), address.port());
    Ok(ClientProxy::new(transport).with_timeout(LIMIT))
}

/// Prices shipments and reports orders.
#[injectable]
impl ShippingClient {
    fn constructor(fulfilment: ClientProxy<Fulfilment>);

    /// Asks for the price of a shipment. Fails with 422 when the country is not served, and with 503 when there is
    /// no answer within 2 seconds.
    pub async fn quote(request: QuoteShipping) -> Result<ShippingQuote> {
        let error = match self.fulfilment.send(quote_shipping(), request).await {
            Ok(quote) => return Ok(quote),
            Err(ClientError::Remote(error)) if code(&error) == Some(COUNTRY_NOT_SERVED) => {
                let message = "We do not ship to this country";
                return Err(UnprocessableEntityException::new(message).into());
            }
            Err(error) => error.to_string(),
        };
        tracing::warn!(error, "no price from fulfilment");
        Err(ServiceUnavailableException::new("Shipping is unavailable").into())
    }

    /// Reports a stored order. A failure is logged, because the order stands.
    pub async fn order_placed(event: OrderPlaced) {
        let order_id = event.order_id;
        let error = match self.fulfilment.emit(ORDER_PLACED, event).await {
            Ok(()) => return,
            Err(error) => error.to_string(),
        };
        tracing::error!(
            order_id,
            error,
            "the order could not be reported and stays `placed`"
        );
    }
}

/// Returns the `code` of an error that the service sent, if it has one.
fn code(error: &RpcException) -> Option<&str> {
    match error.get_error() {
        ExceptionBody::Json(body) => body.get("code")?.as_str(),
        ExceptionBody::Message(_) => None,
    }
}
