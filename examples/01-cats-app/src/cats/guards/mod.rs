//! Guards used by the cats routes.

pub mod roles_guard;

pub use self::roles_guard::{ROLES, RolesGuard, roles};
