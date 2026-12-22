//! Settings of the shop, read from the environment and from `.env` (`@nestjs/config`).

use std::net::SocketAddr;

use pravel_config::{FromEnv, Secret};
use pravel_validation::Validate;

/// Settings of the shop. `Debug` writes `***` for the values that are secret.
#[derive(Debug, Clone, FromEnv, Validate)]
pub struct Config {
    /// `DATABASE_URL`, with its password.
    pub database_url: Secret<String>,
    /// `JWT_SECRET`: signs the tokens.
    #[min_length(32, message = "JWT_SECRET must have at least 32 characters")]
    pub jwt_secret: Secret<String>,
    /// Serves HTTP here.
    #[env("SHOP_HTTP_ADDRESS", default = "127.0.0.1:3000")]
    pub http_address: SocketAddr,
    /// Serves messages here.
    #[env("SHOP_TCP_ADDRESS", default = "127.0.0.1:3001")]
    pub tcp_address: SocketAddr,
    /// Finds the fulfilment service here.
    #[env("FULFILMENT_TCP_ADDRESS", default = "127.0.0.1:3002")]
    pub fulfilment_address: SocketAddr,
}

#[cfg(test)]
mod tests {
    use pravel_config::{ConfigError, ConfigService};

    use super::*;

    /// Reads the settings with one variable replaced, or removed when `value` is `None`.
    fn with(name: &str, value: Option<&str>) -> Result<Config, ConfigError> {
        let mut vars = vec![
            ("DATABASE_URL", "postgres://shop:db-password@localhost/shop"),
            ("JWT_SECRET", "test-secret-test-secret-test-secret"),
        ];
        vars.retain(|(key, _)| *key != name);
        vars.extend(value.map(|value| (name, value)));
        ConfigService::from_vars(vars).read()
    }

    /// E17: every mistake names its variable, and a short secret does not show up in the message.
    #[test]
    fn e17_mistakes_name_the_variable() {
        for (name, value) in [
            ("DATABASE_URL", None),
            ("JWT_SECRET", None),
            ("JWT_SECRET", Some("short-secret")),
            ("SHOP_HTTP_ADDRESS", Some("localhost")),
            ("FULFILMENT_TCP_ADDRESS", Some("3002")),
        ] {
            let message = with(name, value).unwrap_err().to_string();
            assert!(message.contains(name), "{message}");
            assert!(!message.contains("short-secret"));
        }
    }

    /// E17: the defaults apply, and `Debug` hides the secret and the password.
    #[test]
    fn e17_debug_hides_secrets() {
        let config = with("", None).unwrap();
        assert_eq!(config.http_address.to_string(), "127.0.0.1:3000");
        let text = format!("{config:?}");
        assert!(
            text.contains("***") && !text.contains("test-secret") && !text.contains("db-password")
        );
    }
}
