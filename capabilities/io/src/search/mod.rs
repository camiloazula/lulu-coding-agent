//! Local code search (formerly the standalone `ast-search` crate).
//!
//! This is the *local backend's* implementation of structural and text
//! code search — it walks the local filesystem with the gitignore-aware
//! [`ignore`] walker, parses with ast-grep, and matches text with
//! ripgrep's engine. A different sandbox backend (e.g. Docker) would NOT
//! use this module: it would search inside its own substrate, which is
//! exactly why this module lives inside the backend crate rather than in a
//! shared, always-on capability.
//!
//! Two entry points, consumed by the code-intel tools in [`crate::tools`]
//! (`repo_map` / `ast_search` / `text_search`):
//!
//! - [`search`] — structural search via an ast-grep [`Query`].
//! - [`text_search()`] — plain-text / regex line search.

mod language;
mod query;
mod searcher;
mod text_matches;

pub(crate) use language::{
    default_languages, detect_from_path, parse_language, short_name, unknown_language_message,
    Language,
};
pub(crate) use query::Query;
pub(crate) use searcher::{search, search_all, strip_base, SearchOptions, SearchOutcome};
pub(crate) use text_matches::{text_search, ContextLine, TextSearchOptions, TextSearchOutcome};
// The hit types are constructed directly only in the tool formatters' unit
// tests (to assert the `in_test` annotation); re-export them under cfg(test) so
// the non-test build doesn't carry an unused import.
#[cfg(test)]
pub(crate) use searcher::Hit;
#[cfg(test)]
pub(crate) use text_matches::TextSearchHit;
