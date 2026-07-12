pub mod agent;
pub mod api;
pub mod config;
pub mod events;
#[cfg(target_os = "linux")]
pub mod linux;
pub mod microlink;
pub mod notify;
pub mod persistence;
pub mod powerchute;
pub mod shutdown;
pub mod ups;
pub mod upslink;

use std::error::Error;
use std::fmt;

pub type AppResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

#[derive(Debug)]
pub struct AppError {
    message: String,
}

impl AppError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for AppError {}

pub fn app_error(message: impl Into<String>) -> Box<dyn Error + Send + Sync> {
    Box::new(AppError::new(message))
}
