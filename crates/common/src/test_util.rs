//! Helpers for unit tests.

use std::{
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};

use http_body_util::BodyExt;

use crate::{Body, HttpResponse};

/// Runs a future that never has to wait. Panics when it does.
pub(crate) fn run<F: Future>(future: F) -> F::Output {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("the future is not ready"),
    }
}

/// Builds a body from a string.
pub(crate) fn body(text: &str) -> Body {
    Body::from(text.to_owned())
}

/// Splits a response into status, content type and body text.
pub(crate) fn read(response: HttpResponse) -> (u16, Option<String>, String) {
    let status = response.status().as_u16();
    let content_type = response
        .headers()
        .get(http::header::CONTENT_TYPE)
        .map(|value| value.to_str().unwrap().to_owned());
    let bytes = run(response.into_body().collect()).unwrap().to_bytes();
    (
        status,
        content_type,
        String::from_utf8(bytes.to_vec()).unwrap(),
    )
}
