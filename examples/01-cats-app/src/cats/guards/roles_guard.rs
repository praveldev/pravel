//! Guard that checks the caller's role.

use pravel::prelude::*;

/// Lists the roles allowed to call a route.
pub static ROLES: MetadataKey<Vec<String>> = MetadataKey::new("roles");

/// Lists the roles that may call a route (`@Roles('reader')`). Write it as `#[apply(roles(&["reader"]))]` on a route or on
/// the controller.
pub fn roles(allowed: &[&str]) -> Decorators {
    let allowed = allowed.iter().map(|role| (*role).to_owned()).collect();
    Decorators::new().set_metadata(&ROLES, allowed)
}

/// Rejects callers whose `x-role` header is not in the route's [`ROLES`].
///
/// A real application would read the role from a verified token, not from a header the caller controls.
#[injectable]
impl CanActivate for RolesGuard {
    fn constructor(reflector: Reflector);

    /// Allows the request when no role is required or the caller has one. Fails outside HTTP.
    async fn can_activate(ctx: &ExecutionContext) -> Result<bool> {
        let Some(roles) = self
            .reflector
            .get_all_and_override(&ROLES, &[ctx.get_handler(), ctx.get_class()])
        else {
            return Ok(true);
        };
        let request = ctx.switch_to_http()?.get_request();
        let role = request.headers().get("x-role");
        let role = role.and_then(|value| value.to_str().ok());
        Ok(role.is_some_and(|role| roles.iter().any(|allowed| allowed == role)))
    }
}
