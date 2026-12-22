//! Reads the variables of a `.env` file.

use std::{collections::HashMap, marker::PhantomData};

use pravel::prelude::*;

use super::ConfigOptions;

/// The variables of the file that the options point to.
pub struct ConfigService<O> {
    variables: HashMap<String, String>,
    marker: PhantomData<fn() -> O>,
}

#[injectable]
impl<O: ModuleOptions<Options = ConfigOptions>> ConfigService<O> {
    /// Reads `<folder>/<NODE_ENV>.env`, `development` by default. Fails when the file cannot be read.
    pub async fn new(options: Arc<ConfigOptions>) -> Result<Self> {
        let environment = std::env::var("NODE_ENV").unwrap_or_else(|_| "development".to_owned());
        let file = options.folder.join(format!("{environment}.env"));
        let text = std::fs::read_to_string(file)?;
        let variables = text
            .lines()
            .filter_map(|line| line.split_once('='))
            .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
            .collect();
        Ok(Self {
            variables,
            marker: PhantomData,
        })
    }
}

impl<O> ConfigService<O> {
    /// Returns a variable. Fails when the file does not have it.
    pub fn get(&self, key: &str) -> Result<String> {
        let value = self.variables.get(key).cloned();
        value.ok_or_else(|| InternalServerErrorException::new(format!("{key} is not set")).into())
    }
}
