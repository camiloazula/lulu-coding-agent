//! The arguments of the three tools, one file each.

mod ast_search;
mod detect_languages;
mod repo_map;

pub(crate) use ast_search::AstSearchArgs;
pub(crate) use detect_languages::DetectLanguagesArgs;
pub(crate) use repo_map::RepoMapArgs;
