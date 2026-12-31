//! Pages of a list.

use pravel_validation::dto;

/// Which part of a list to return: `?page=1&limit=20`.
#[dto]
#[derive(Debug, Clone, Copy)]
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
    pub fn offset(&self) -> u64 {
        (self.page - 1).unsigned_abs() * self.size()
    }

    /// Returns how many items a page holds, as a query takes it.
    pub fn size(&self) -> u64 {
        self.limit.unsigned_abs()
    }

    /// Builds the answer from the items of this page and the number of all items.
    pub fn of<T>(self, (items, total): (Vec<T>, u64)) -> Paged<T> {
        let Self { page, limit } = self;
        Paged {
            items,
            total: i64::try_from(total).unwrap_or(i64::MAX),
            page,
            limit,
        }
    }
}

/// One page of a list.
#[dto(response)]
#[derive(Debug)]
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
