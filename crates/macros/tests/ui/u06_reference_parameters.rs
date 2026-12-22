//! U6: borrowed parameters of `new` and of a route, and borrowed fields. The module reports nothing.

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Database;

/// Service.
struct CatsService;

#[injectable]
impl CatsService {
    /// Borrows its dependency.
    fn new(_database: &Database) -> Self {
        Self
    }
}

/// Controller without fields.
struct Cats;

#[controller]
impl Cats {
    /// Borrows text.
    #[get(":name")]
    fn find(&self, #[param("name")] name: &str) -> String {
        name.to_owned()
    }

    /// Borrows a struct.
    #[get]
    fn all(&self, #[query] filter: &Value) -> Value {
        filter.clone()
    }
}

/// Borrows its dependency in a field.
#[injectable]
struct DogsService {
    database: &'static Database,
}

/// Service whose dependencies are not wrapped in one more `Arc`.
struct BirdsService;

#[injectable]
impl BirdsService {
    /// Borrows a shared provider and the `Reflector` of pravel.
    fn new(_database: &Arc<Database>, _reflector: &Reflector) -> Self {
        Self
    }
}

/// Borrows a shared provider and the `Reflector` of pravel in fields.
#[injectable]
struct FishService {
    database: &'static Arc<Database>,
    reflector: &'static pravel::Reflector,
}

/// Lists the services.
#[module(providers = [Database, CatsService, DogsService, BirdsService, FishService])]
struct Root;

/// Never runs.
fn main() {}
