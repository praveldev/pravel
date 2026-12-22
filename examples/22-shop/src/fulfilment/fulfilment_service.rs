//! Prices and dispatches shipments.

use pravel::prelude::*;
use serde_json::json;

use super::Shop;
use crate::messages::{
    COUNTRY_NOT_SERVED, OrderPlaced, QuoteShipping, SHIPMENT_DISPATCHED, ShipmentDispatched,
    ShippingQuote,
};

/// Knows the prices, and reports to the shop. It keeps no state.
#[injectable]
impl FulfilmentService {
    fn constructor(shop: ClientProxy<Shop>);

    /// Prices a shipment: a base for the country and an amount for each piece. Fails with an `RpcException` with the
    /// code `COUNTRY_NOT_SERVED` for any other country.
    pub fn quote(&self, request: &QuoteShipping) -> Result<ShippingQuote> {
        let (base, piece) = match request.country.as_str() {
            "VN" => (300, 50),
            "DE" => (900, 100),
            "US" => (1500, 150),
            country => {
                return Err(RpcException::new(json!({
                    "code": COUNTRY_NOT_SERVED,
                    "message": format!("{country} is not served"),
                }))
                .into());
            }
        };
        let shipping_cents = request.quantity.saturating_mul(piece).saturating_add(base);
        Ok(ShippingQuote { shipping_cents })
    }

    /// Sends the order on its way and tells the shop. The same order always gets the same code, so a repeated event
    /// does no harm. Fails when the shop cannot be reached.
    pub async fn dispatch(order: OrderPlaced) -> Result<()> {
        let order_id = order.order_id;
        let event = ShipmentDispatched {
            order_id,
            tracking_code: format!("TRACK-{order_id}"),
        };
        self.shop.emit(SHIPMENT_DISPATCHED, event).await?;
        tracing::info!(order_id, country = order.country, "shipment dispatched");
        Ok(())
    }
}
