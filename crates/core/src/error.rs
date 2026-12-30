//! Errors of the application itself, as opposed to those of a request.

use std::{error::Error, fmt};

use pravel_common::{Exception, Method};

/// Failure to create, initialize, serve or shut down an application.
#[non_exhaustive]
pub enum AppError {
    /// The application was created in a program that `#[pravel::main]` or `pravel::run` did not start.
    NotStartedByMain,
    /// A module's `create` failed.
    #[non_exhaustive]
    Module {
        /// Name of the module.
        module: &'static str,
        /// Error returned by `create`.
        source: Exception,
    },
    /// A lifecycle hook failed.
    #[non_exhaustive]
    Hook {
        /// Name of the hook method.
        hook: &'static str,
        /// Name of the module that registered the hook.
        module: &'static str,
        /// Error returned by the hook.
        source: Exception,
    },
    /// Two handlers claim the same method and path.
    #[non_exhaustive]
    DuplicateRoute {
        /// HTTP method of both routes.
        method: Method,
        /// Full path of the second route.
        path: String,
        /// The two controllers and their versions, when they are known.
        detail: Option<String>,
    },
    /// A path is malformed or conflicts with another one.
    #[non_exhaustive]
    InvalidRoute {
        /// Full path of the route.
        path: String,
        /// What is wrong with it.
        reason: String,
    },
    /// The options of `enable_versioning` can never match a request, such as a header name with a space.
    #[non_exhaustive]
    InvalidVersioning {
        /// What is wrong with them.
        reason: String,
    },
    /// A handler of another transport is declared wrongly, or an argument does not fit the transport of its
    /// handler.
    #[non_exhaustive]
    InvalidHandler {
        /// `Controller::method`.
        handler: String,
        /// What is wrong with it.
        reason: String,
    },
    /// The server cannot listen on an address, for example because it is taken.
    #[non_exhaustive]
    Listen {
        /// Where the server was to listen, such as `0.0.0.0:3000` or `tcp://127.0.0.1:3001`.
        address: String,
        /// Why binding failed.
        source: std::io::Error,
    },
    /// A crate outside the core cannot start.
    #[non_exhaustive]
    Extension {
        /// Name of the crate, such as `openapi`.
        name: &'static str,
        /// What is wrong.
        reason: String,
    },
    /// The operation needs `init` first.
    NotInitialized,
    /// A previous `init` failed; create a new application.
    InitFailed,
    /// The application was shut down and cannot be initialized.
    Closed,
    /// Binding or serving failed.
    Io(std::io::Error),
    /// A framework invariant was broken.
    Internal(&'static str),
    /// The testing module was used wrongly: an override replaced nothing, or `get` found no single instance.
    #[cfg(feature = "__testing")]
    Testing(String),
}

impl AppError {
    /// Creates `InvalidRoute`, for an adapter that cannot register a route.
    pub fn invalid_route(path: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::InvalidRoute {
            path: path.into(),
            reason: reason.into(),
        }
    }

    /// Creates `Listen`, for a transport that cannot bind its address.
    pub fn listen(address: impl Into<String>, source: std::io::Error) -> Self {
        Self::Listen {
            address: address.into(),
            source,
        }
    }

    /// Creates `Extension`, for a crate outside the core that cannot start.
    pub fn extension(name: &'static str, reason: impl Into<String>) -> Self {
        Self::Extension {
            name,
            reason: reason.into(),
        }
    }

    /// Creates `InvalidHandler`, for a transport crate that finds a handler of its own declared wrongly.
    pub fn invalid_handler(handler: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::InvalidHandler {
            handler: handler.into(),
            reason: reason.into(),
        }
    }
}

impl fmt::Display for AppError {
    /// Describes the failure, including the message of its source.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotStartedByMain => f.write_str(
                "the application was not started by `#[pravel::main]`. Put `#[pravel::main]` on \
                 `async fn main()` in place of `#[tokio::main]`, or call `pravel::run`. In a test, \
                 add `pravel-testing` to the dev-dependencies",
            ),
            Self::Module { module, source } => {
                write!(f, "module `{module}` could not be created: {source}")
            }
            Self::Hook {
                hook,
                module,
                source,
            } => write!(f, "`{hook}` failed in module `{module}`: {source}"),
            Self::DuplicateRoute {
                method,
                path,
                detail,
            } => {
                write!(f, "route {method} {path} is declared twice")?;
                match detail {
                    Some(detail) => write!(f, ": by {detail}"),
                    None => Ok(()),
                }
            }
            Self::InvalidRoute { path, reason } => write!(f, "invalid route `{path}`: {reason}"),
            Self::InvalidVersioning { reason } => write!(f, "invalid versioning options: {reason}"),
            Self::InvalidHandler { handler, reason } => {
                write!(f, "invalid handler `{handler}`: {reason}")
            }
            Self::Listen { address, source } => {
                write!(f, "cannot listen on {address}: {source}")
            }
            Self::Extension { name, reason } => write!(f, "{name}: {reason}"),
            Self::NotInitialized => f.write_str("the application is not initialized"),
            Self::InitFailed => {
                f.write_str("a previous `init` failed; create a new application to try again")
            }
            Self::Closed => f.write_str("the application was closed"),
            Self::Io(error) => write!(f, "server error: {error}"),
            Self::Internal(reason) => write!(f, "internal framework error: {reason}"),
            #[cfg(feature = "__testing")]
            Self::Testing(reason) => f.write_str(reason),
        }
    }
}

impl fmt::Debug for AppError {
    /// Writes the text of `Display`, then the causes it does not show, one per line. `main` prints this form
    /// when it returns an error.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}")?;
        // `Display` already shows the first cause.
        let mut cause = self.source().and_then(Error::source);
        while let Some(error) = cause {
            write!(f, "\n  caused by: {error}")?;
            cause = error.source();
        }
        Ok(())
    }
}

impl Error for AppError {
    /// Returns the underlying error, if any.
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Module { source, .. } | Self::Hook { source, .. } => Some(source.as_error()),
            Self::Io(error) | Self::Listen { source: error, .. } => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for AppError {
    /// Wraps a binding or serving error.
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An error with a cause of its own.
    #[derive(Debug)]
    struct Outer(Inner);

    /// The cause of [`Outer`].
    #[derive(Debug)]
    struct Inner;

    impl fmt::Display for Outer {
        /// Writes a fixed text.
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("outer")
        }
    }

    impl fmt::Display for Inner {
        /// Writes a fixed text.
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("inner")
        }
    }

    impl Error for Outer {
        /// Returns the inner error.
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            Some(&self.0)
        }
    }

    impl Error for Inner {}

    /// `Debug` is the text of `Display`, then the causes that `Display` does not show.
    #[test]
    fn debug_writes_the_display_text_and_the_causes() {
        let error = AppError::listen("0.0.0.0:3000", std::io::Error::other(Outer(Inner)));
        assert_eq!(error.to_string(), "cannot listen on 0.0.0.0:3000: outer");
        assert_eq!(
            format!("{error:?}"),
            "cannot listen on 0.0.0.0:3000: outer\n  caused by: inner"
        );
        assert_eq!(
            format!("{:?}", AppError::Closed),
            "the application was closed"
        );
    }
}
