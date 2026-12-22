//! Requests to an application in process, the job of `supertest`.

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, header::CONTENT_TYPE},
};
use pravel_common::{Bytes, Exception, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use pravel_core::{App, AppError, Module};
use pravel_platform_axum::AxumAdapter;
use serde::{Serialize, de::DeserializeOwned};
use tower::ServiceExt;

/// Sends requests to an application, in process (the job of `supertest`). The application must be initialized.
///
/// The result does not borrow the application, so it still works after `listen` has taken it.
pub fn request<M: Module>(app: &App<M, AxumAdapter>) -> TestAgent {
    TestAgent {
        service: app.get_http_service().ok(),
    }
}

/// Chooses the method and path of a request. Can be used for many requests.
#[must_use = "choose a method, such as `get(\"/\")`"]
#[derive(Clone)]
pub struct TestAgent {
    /// The router, `None` when the application was not initialized.
    service: Option<Router>,
}

impl TestAgent {
    /// Prepares `GET path`. The path may have a query string.
    pub fn get(&self, path: &str) -> TestRequest {
        self.method(Method::GET, path)
    }

    /// Prepares `POST path`.
    pub fn post(&self, path: &str) -> TestRequest {
        self.method(Method::POST, path)
    }

    /// Prepares `PUT path`.
    pub fn put(&self, path: &str) -> TestRequest {
        self.method(Method::PUT, path)
    }

    /// Prepares `PATCH path`.
    pub fn patch(&self, path: &str) -> TestRequest {
        self.method(Method::PATCH, path)
    }

    /// Prepares `DELETE path`.
    pub fn delete(&self, path: &str) -> TestRequest {
        self.method(Method::DELETE, path)
    }

    /// Prepares a request with any method.
    pub fn method(&self, method: Method, path: &str) -> TestRequest {
        TestRequest {
            service: self.service.clone(),
            method,
            path: path.to_owned(),
            headers: HeaderMap::new(),
            body: Bytes::new(),
            mistake: None,
        }
    }
}

/// A request that has not been sent. Mistakes in it are reported by `send`.
#[must_use = "a request does nothing until `send`"]
pub struct TestRequest {
    service: Option<Router>,
    method: Method,
    path: String,
    headers: HeaderMap,
    body: Bytes,
    /// The first mistake of a header or the body. A bad path is found by `send`, which comes first.
    mistake: Option<Exception>,
}

impl TestRequest {
    /// Adds a header. A second `content-type` replaces the first, so the one set by the user wins.
    pub fn header(mut self, name: &str, value: &str) -> Self {
        let name = HeaderName::try_from(name).map_err(Exception::from);
        let value = HeaderValue::try_from(value).map_err(Exception::from);
        match (name, value) {
            (Ok(name), Ok(value)) => {
                // A content type set by the user replaces the one that `json` chose.
                if name == CONTENT_TYPE {
                    self.headers.insert(name, value);
                } else {
                    self.headers.append(name, value);
                }
            }
            (Err(error), _) | (_, Err(error)) => self.mistake = self.mistake.or(Some(error)),
        }
        self
    }

    /// Sets a JSON body and, unless a content type is set already, `application/json`.
    pub fn json(mut self, body: impl Serialize) -> Self {
        match serde_json::to_vec(&body) {
            Ok(bytes) => {
                self.body = Bytes::from(bytes);
                // A content type that the user set stays, whatever the order of the calls.
                if !self.headers.contains_key(CONTENT_TYPE) {
                    self.headers
                        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
                }
            }
            Err(error) => self.mistake = self.mistake.or(Some(Exception::from(error))),
        }
        self
    }

    /// Sets the body as it is. Set the content type with `header`.
    pub fn body(mut self, body: impl Into<Bytes>) -> Self {
        self.body = body.into();
        self
    }

    /// Sends the request and reads the whole response. An error status is not a failure.
    /// Fails when the application is not initialized, the request is invalid or the body breaks off.
    pub async fn send(self) -> pravel_common::Result<TestResponse> {
        let Some(service) = self.service else {
            return Err(Exception::from(AppError::NotInitialized));
        };
        let mut request = Request::builder()
            .method(self.method)
            .uri(self.path.as_str())
            .body(Body::from(self.body))
            .map_err(Exception::from)?;
        if let Some(mistake) = self.mistake {
            return Err(mistake);
        }
        request.headers_mut().extend(self.headers);
        let response = match service.oneshot(request).await {
            Ok(response) => response,
            Err(never) => match never {},
        };
        let (parts, body) = response.into_parts();
        let body = to_bytes(body, usize::MAX).await.map_err(Exception::from)?;
        Ok(TestResponse {
            status: parts.status,
            headers: parts.headers,
            body,
        })
    }
}

/// A complete response.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct TestResponse {
    /// The status.
    pub status: StatusCode,
    /// The headers.
    pub headers: HeaderMap,
    /// The body.
    pub body: Bytes,
}

impl TestResponse {
    /// Reads the body as JSON. Fails when it does not fit `T`.
    pub fn json<T: DeserializeOwned>(&self) -> pravel_common::Result<T> {
        serde_json::from_slice(&self.body).map_err(Exception::from)
    }

    /// Returns the body as text, with invalid bytes replaced.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}
