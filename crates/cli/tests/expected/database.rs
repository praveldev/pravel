//! The connection to the database (`TypeOrmModule.forRoot`).

use pravel::prelude::*;
use pravel_orm::OrmOptions;

use crate::migrations::Migrator;

/// Names the database.
pub struct MainDb;

impl ModuleOptions for MainDb {
    type Options = OrmOptions;
    type Imports = ();

    /// Reads `DATABASE_URL` and runs the new migrations at the start. Without it, a development build uses the file
    /// `app.db`, and a release build fails.
    async fn create((): ()) -> Result<OrmOptions> {
        let url = match std::env::var("DATABASE_URL") {
            Ok(url) => url,
            Err(_) if cfg!(debug_assertions) => "sqlite:app.db?mode=rwc".to_owned(),
            Err(_) => return Err(InternalServerErrorException::new("set DATABASE_URL").into()),
        };
        Ok(OrmOptions::new(url)
            .migrations::<Migrator>()
            .entities(|list| list.register(crate::products::Product)))
    }
}
