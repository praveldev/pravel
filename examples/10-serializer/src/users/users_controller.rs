//! HTTP routes of the users.

use pravel::prelude::*;

use super::user_entity::{RoleEntity, UserEntity};
use crate::common::HideEmailInterceptor;

/// Serves `/users`.
#[controller("users")]
#[use_interceptors(HideEmailInterceptor)]
impl UsersController {
    /// Returns one user with everything stored; the serialization decides what leaves.
    #[get("me")]
    pub fn me() -> UserEntity {
        UserEntity {
            id: 1,
            first_name: "Kamil".to_owned(),
            last_name: "Mysliwiec".to_owned(),
            email: "kamil@example.com".to_owned(),
            password: "secret".to_owned(),
            role: RoleEntity {
                id: 1,
                name: "admin".to_owned(),
            },
        }
    }
}
