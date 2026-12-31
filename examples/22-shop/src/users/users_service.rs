//! Stores accounts.

use pravel::prelude::*;
use pravel_orm::{Repository, prelude::*};

use super::{Account, PasswordHash, User, account};
use crate::database::MainDb;

/// Creates and finds accounts.
#[injectable]
impl UsersService {
    fn constructor(accounts: Repository<Account, MainDb>);

    /// Stores an account with the role `customer`. Fails with the error of the database when the email is taken.
    pub async fn create(email: &str, password_hash: String) -> Result<User> {
        // The columns that are not set, such as the role, get their default in the database.
        let row = account::ActiveModel {
            email: Set(email.to_owned()),
            password_hash: Set(PasswordHash(password_hash)),
            ..Default::default()
        };
        Ok(self.accounts.insert(row).await?.into())
    }

    /// Returns what a login needs, or `None` for an unknown email. Fails when the database does.
    pub async fn find_by_email(email: &str) -> Result<Option<Account>> {
        let filter = account::Column::Email.eq(email);
        self.accounts.find_one_by(filter).await
    }
}
