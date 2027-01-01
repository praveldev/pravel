//! The entity of the NestJS sample. The attributes on the fields do what `class-transformer`
//! decorators do. `@Transform` has no attribute of pravel: it is the one `#[serde(..)]` here.

use pravel::prelude::*;
use pravel::serde::Serializer;

/// A role of a user.
#[interface(response)]
pub struct RoleEntity {
    /// Id.
    pub id: u32,
    /// Name.
    pub name: String,
}

/// A user, as it is stored and as it is written.
#[interface(response)]
pub struct UserEntity {
    /// Id.
    pub id: u32,
    /// First name.
    #[expose(name = "firstName")]
    pub first_name: String,
    /// Last name.
    #[expose(name = "lastName")]
    pub last_name: String,
    /// Address, for administrators only: see `HideEmailInterceptor`.
    pub email: String,
    /// Never written (`@Exclude()`).
    #[exclude]
    pub password: String,
    /// Written as its name (`@Transform(({ value }) => value.name)`).
    #[serde(serialize_with = "role_name")]
    pub role: RoleEntity,
}

/// Writes the name of the role instead of the role. Fails when the serializer does.
fn role_name<S: Serializer>(role: &RoleEntity, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&role.name)
}
