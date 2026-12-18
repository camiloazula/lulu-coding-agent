//! How a `read` result's summary tells a directory's listing from a file's
//! lines.

/// The first word of a `read` result's summary when it lists a directory.
/// A stored result keeps its summary and not its data (a journal's event), so
/// this word is what tells a listing from a file's lines.
pub const LISTING_WORD: &str = "DIR";

/// Whether `summary` is a listing's.
#[must_use]
pub fn is_listing(summary: &str) -> bool {
    summary.starts_with("DIR ")
}

#[cfg(test)]
mod tests;
