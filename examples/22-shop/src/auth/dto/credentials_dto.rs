//! Body of `POST /auth/register` and `POST /auth/login`.

use pravel_openapi::JsonSchema;
use pravel_validation::Validate;
use serde::Deserialize;

/// An email and a password. Not `Debug`, so that the password cannot get into a log.
#[derive(Deserialize, Validate, JsonSchema)]
pub struct CredentialsDto {
    /// Spaces around it and capitals do not matter.
    #[validate_by(|email| is_email(email), "email must be an email")]
    pub email: String,
    /// The password in plain text.
    #[length(12, 128, message = "password must have 12 to 128 characters")]
    pub password: String,
}

impl CredentialsDto {
    /// Returns the email as it is stored: trimmed and in lower case.
    pub fn normalized_email(&self) -> String {
        normalize(&self.email)
    }
}

/// Trims an email and puts it in lower case.
fn normalize(email: &str) -> String {
    email.trim().to_lowercase()
}

/// Tells whether the normalized text has the shape of an email. `#[is_email]` would refuse the spaces around it.
fn is_email(text: &str) -> bool {
    let email = normalize(text);
    let has_shape = email.split_once('@').is_some_and(|(name, domain)| {
        !name.is_empty() && !domain.is_empty() && !domain.contains('@')
    });
    // PostgreSQL refuses a NUL character in a text, so this rule also prevents a 500.
    let is_plain = !email.chars().any(|c| c.is_whitespace() || c.is_control());
    has_shape && is_plain && email.len() <= 254
}
