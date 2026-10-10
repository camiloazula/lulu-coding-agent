//! `capability-web-fetch` — fetch a URL and return cleaned-up content
//! for the model.
//!
//! Single tool `web_fetch(url)`. The capability handles:
//!
//! - **SSRF protection**: only `http`/`https`; reject loopback/private
//!   IP literals + known local hostnames; resolve DNS and reject if any
//!   answer is private/loopback, then pin the connection to the validated
//!   IPs (anti-rebinding). Redirects are followed manually so every hop is
//!   re-validated through the same gate.
//! - **Body cap**: hard byte ceiling on the download (Content-Length
//!   pre-check + post-read guard) so a hostile endpoint can't exhaust memory.
//! - **Transport**: [`primp`] with a Chrome-fingerprint impersonation
//!   so Cloudflare-protected pages don't 403 us.
//! - **Content-type dispatch**: HTML -> markdown via `htmd`; JSON ->
//!   fenced code block; `text/markdown` and `text/plain` pass through;
//!   anything else (images, binary) returns a typed error rather than
//!   raw bytes — the model can't do anything with them.
//! - **Size cap**: 50 000 chars (matches pydantic-ai's
//!   `web_fetch_tool` default). Truncation is surfaced as typed data.
//! - **Timeout**: 30 seconds.
//!
//! Zero shared code with `capability-web-search-ddg` — independently
//! togglable / swappable via the slot system (`Slot("web-fetch")`).

mod content;
mod fetch;
mod ssrf;
mod tools;
#[cfg(test)]
mod golden_schemas;

pub use tools::{register, WebFetchCapability, WebFetchData};

#[cfg(test)]
use capabilities_core::ToolResponse;
#[cfg(test)]
use content::{cap_and_clean, dispatch, strip_blocks};
#[cfg(test)]
use fetch::{FetchError, DEFAULT_MAX_CHARS};
#[cfg(test)]
use ssrf::validate_url;

#[cfg(test)]
mod tests;
