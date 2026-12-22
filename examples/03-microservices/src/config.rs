//! Settings of the three programs, read from environment variables.

use std::{env, io};

/// Where the programs listen and which service the gateway calls.
///
/// | Variable | Meaning | Default |
/// |---|---|---|
/// | `MATH_HTTP_PORT` | HTTP port of the gateway and of the hybrid application | `3000` |
/// | `MATH_SERVICE_HOST` | Address the service binds, and the gateway connects to | `127.0.0.1` |
/// | `MATH_SERVICE_PORT` | TCP port of the service | `3001` |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// HTTP port.
    pub http_port: u16,
    /// Host of the service.
    pub service_host: String,
    /// TCP port of the service.
    pub service_port: u16,
}

impl Config {
    /// Reads the variables, with the defaults of the table above. Fails when a port is not a number from 0 to 65535.
    pub fn from_env() -> io::Result<Self> {
        Self::from_lookup(|name| env::var(name).ok())
    }

    /// Builds the settings from any source of variables, so that a test needs no real environment.
    /// Fails like [`Config::from_env`].
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> io::Result<Self> {
        Ok(Self {
            http_port: port(&lookup, "MATH_HTTP_PORT", 3000)?,
            service_host: lookup("MATH_SERVICE_HOST").unwrap_or_else(|| "127.0.0.1".to_owned()),
            service_port: port(&lookup, "MATH_SERVICE_PORT", 3001)?,
        })
    }
}

/// Reads one port, or returns `default` when the variable is not set. Fails when it is not a valid port.
fn port(lookup: &impl Fn(&str) -> Option<String>, name: &str, default: u16) -> io::Result<u16> {
    let Some(text) = lookup(name) else {
        return Ok(default);
    };
    text.parse().map_err(|_| {
        let message = format!("{name} must be a port number, got `{text}`");
        io::Error::new(io::ErrorKind::InvalidInput, message)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The defaults apply when nothing is set, and set values win.
    #[test]
    fn defaults_and_overrides() {
        let defaults = Config::from_lookup(|_| None).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(defaults.http_port, 3000);
        assert_eq!(defaults.service_host, "127.0.0.1");
        assert_eq!(defaults.service_port, 3001);
        let set = Config::from_lookup(|name| match name {
            "MATH_HTTP_PORT" => Some("8080".to_owned()),
            "MATH_SERVICE_HOST" => Some("0.0.0.0".to_owned()),
            "MATH_SERVICE_PORT" => Some("9000".to_owned()),
            _ => None,
        })
        .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!((set.http_port, set.service_port), (8080, 9000));
        assert_eq!(set.service_host, "0.0.0.0");
    }

    /// A port that is not a number is refused, with the name of the variable.
    #[test]
    fn invalid_port_is_refused() {
        let result = Config::from_lookup(|_| Some("abc".to_owned()));
        let message = result.err().map(|error| error.to_string());
        assert_eq!(
            message.as_deref(),
            Some("MATH_HTTP_PORT must be a port number, got `abc`")
        );
    }
}
