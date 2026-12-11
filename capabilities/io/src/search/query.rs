//! Compiled ast-grep pattern, ready to run against parse trees.

use ast_grep_core::Pattern as GrepPattern;
use thiserror::Error;

use super::language::Language;

#[derive(Debug, Error)]
pub(crate) enum QueryError {
    #[error("query compile failed: {0}")]
    Compile(String),
}

/// A compiled ast-grep pattern for one language.
///
/// The pattern language is ast-grep's friendly syntax:
///
/// - `fn $NAME($$$) { $$$ }`  — any function definition; `$NAME`
///   captures the name.
/// - `impl $TRAIT for $TYPE { $$$ }` — any impl block.
/// - `$VAR.unwrap()`           — any `.unwrap()` call.
///
/// `$VAR` matches a single node; `$$$` matches zero or more nodes.
/// `$_` matches anything without capturing.
pub(crate) struct Query {
    pub(crate) language: Language,
    pub(crate) inner: GrepPattern,
}

impl Query {
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(crate) fn new(language: Language, pattern: &str) -> Result<Self, QueryError> {
        let inner = GrepPattern::try_new(pattern, language)
            .map_err(|e| QueryError::Compile(format!("{e:?}")))?;
        Ok(Self { language, inner })
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    #[test]
    fn compiles_simple_function_pattern() {
        let q = Query::new(Language::Rust, "fn $NAME() { $$$ }");
        assert!(q.is_ok(), "expected compile success");
    }

    #[test]
    fn compiles_method_call_pattern() {
        let q = Query::new(Language::Rust, "$X.unwrap()");
        assert!(q.is_ok());
    }
}
