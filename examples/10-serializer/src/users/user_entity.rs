//! The entity of the NestJS sample. `serde` attributes do what `class-transformer` decorators do.

use serde::{Serialize, Serializer};

/// A role of a user.
#[derive(Serialize)]
pub struct RoleEntity {
    /// Id.
    pub id: u32,
    /// Name.
    pub name: String,
}

/// A user, as it is stored and as it is written.
#[derive(Serialize)]
pub struct UserEntity {
    /// Id.
    pub id: u32,
    /// First name.
    #[serde(rename = "firstName")]
    pub first_name: String,
    /// Last name.
    #[serde(rename = "lastName")]
    pub last_name: String,
    /// Address, for administrators only: see `HideEmailInterceptor`.
    pub email: String,
    /// Never written (`@Exclude()`).
    #[serde(skip)]
    pub password: String,
    /// Written as its name (`@Transform(({ value }) => value.name)`).
    #[serde(serialize_with = "role_name")]
    pub role: RoleEntity,
}

/// Writes the name of the role instead of the role. Fails when the serializer does.
fn role_name<S: Serializer>(role: &RoleEntity, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&role.name)
}
