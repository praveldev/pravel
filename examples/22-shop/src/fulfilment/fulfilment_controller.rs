//! The messages of the fulfilment service.

use pravel::prelude::*;

use super::FulfilmentService;
use crate::messages::{ORDER_PLACED, OrderPlaced, QuoteShipping, ShippingQuote, quote_shipping};

/// Serves the messages of the shop.
#[controller]
impl FulfilmentController {
    fn constructor(fulfilment: FulfilmentService);

    /// Prices a shipment. Fails with an `RpcException` when the country is not served.
    #[message_pattern(quote_shipping())]
    pub async fn quote(#[payload] request: QuoteShipping) -> Result<ShippingQuote> {
        self.fulfilment.quote(&request)
    }

    /// Dispatches a new order. Fails when the shop cannot be told; the failure is only logged.
    #[event_pattern(ORDER_PLACED)]
    pub async fn order_placed(#[payload] order: OrderPlaced) -> Result<()> {
        self.fulfilment.dispatch(order).await
    }
}
