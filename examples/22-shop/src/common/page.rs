//! Pages of a list.

use pravel_openapi::JsonSchema;
use pravel_validation::Validate;
use serde::{Deserialize, Serialize};

/// Which part of a list to return: `?page=1&limit=20`.
#[derive(Debug, Clone, Copy, Deserialize, Validate, JsonSchema)]
#[serde(default)]
pub struct Page {
    /// Number of the page, from 1.
    #[min(1, message = "page must be between 1 and 100000")]
    #[max(100_000, message = "page must be between 1 and 100000")]
    pub page: i64,
    /// Items on a page.
    #[min(1, message = "limit must be between 1 and 100")]
    #[max(100, message = "limit must be between 1 and 100")]
    pub limit: i64,
}

impl Default for Page {
    /// Returns the first 20 items.
    fn default() -> Self {
        Self { page: 1, limit: 20 }
    }
}

impl Page {
    /// Returns how many items come before this page.
    pub fn offset(&self) -> i64 {
        (self.page - 1) * self.limit
    }

    /// Builds the answer from the items of this page and the number of all items.
    pub fn of<T>(self, (items, total): (Vec<T>, i64)) -> Paged<T> {
        let Self { page, limit } = self;
        Paged {
            items,
            total,
            page,
            limit,
        }
    }
}

/// One page of a list.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Paged<T> {
    /// The items of this page.
    pub items: Vec<T>,
    /// The number of all items.
    pub total: i64,
    /// Number of this page.
    pub page: i64,
    /// Items on a page.
    pub limit: i64,
}
