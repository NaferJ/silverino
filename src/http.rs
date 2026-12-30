use anyhow::{Context, Result};
use std::time::Duration;

pub const UA: &str = concat!(
    "silverino/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/NaferJ/silverino)"
);

/// Shared reqwest client: rustls, 15s timeouts, our user agent.
pub fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(UA)
        .timeout(Duration::from_secs(15))
        .build()
        .context("build http client")
}
