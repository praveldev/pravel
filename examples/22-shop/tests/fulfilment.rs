//! The fulfilment service alone, in memory.

// Clippy allows `unwrap` in test functions only, not in the helpers they share.
#![allow(clippy::unwrap_used)]

mod common;

use common::Fakes;
use pravel::prelude::*;
use serde_json::json;
use shop::messages::{ORDER_PLACED, OrderPlaced, QuoteShipping, ShippingQuote, quote_shipping};

/// E13: a quote has a base and an amount for each piece; a country without delivery is an error with a code.
#[tokio::test]
async fn e13_quotes_a_shipment() {
    let fakes = Fakes::start().await;
    let client = fakes.client();
    let request = |country: &str| QuoteShipping {
        country: country.to_owned(),
        quantity: 3,
    };
    let quote: ShippingQuote = client.send(quote_shipping(), request("VN")).await.unwrap();
    assert_eq!(quote.shipping_cents, 450);
    let refused = client
        .send::<ShippingQuote>(quote_shipping(), request("XX"))
        .await;
    let Err(ClientError::Remote(error)) = refused else {
        panic!("XX was priced");
    };
    let expected = json!({ "code": "COUNTRY_NOT_SERVED", "message": "XX is not served" });
    assert_eq!(error.get_error(), &ExceptionBody::Json(expected));
    fakes.close().await;
}

/// E13: an order that was placed is dispatched, and the shop is told. In memory `emit` waits for the handlers.
#[tokio::test]
async fn e13_reports_the_shipment() {
    let fakes = Fakes::start().await;
    let order = OrderPlaced {
        order_id: 7,
        country: "VN".to_owned(),
    };
    fakes.client().emit(ORDER_PLACED, order).await.unwrap();
    assert_eq!(fakes.dispatched(), ["TRACK-7"]);
    fakes.close().await;
}
