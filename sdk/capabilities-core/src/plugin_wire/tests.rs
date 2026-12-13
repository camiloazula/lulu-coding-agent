//! The wire contract's tests, by what they check.

mod contract;
mod conversions;
mod goldens;
mod pages;

use serde::de::DeserializeOwned;

fn parse<T: DeserializeOwned>(text: &str) -> Result<T, serde_json::Error> {
    serde_json::from_str(text)
}
