//! What `search_tools` reads and answers: its argument and result types, and the search of the
//! hidden tools, the discovery note and the query's words, unit-tested without the session state.

use std::collections::HashSet;

use model::ToolDef;
use serde::{Deserialize, Serialize};
use tool_macro::{ToolArgs, ToolResult};

use crate::state::CatalogEntry;

/// Arguments for `search_tools`.
#[derive(Debug, Clone, Serialize, Deserialize, ToolArgs)]
pub(crate) struct SearchToolsArgs {
    #[field(description = "Words for what you need to do, such as \"fetch a web page\".")]
    pub(crate) query: Option<String>,
}

/// A tool that `search_tools` just loaded.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(description = "A tool that `search_tools` just loaded.")]
pub(crate) struct LoadedTool {
    #[field(description = "The tool's name — call it directly on your next step.")]
    pub(crate) name: String,
    #[field(description = "What the tool does.")]
    pub(crate) description: String,
}

/// Typed payload: the tools now loaded and callable.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(description = "Typed payload: the tools now loaded and callable.")]
pub(crate) struct SearchToolsData {
    #[field(description = "Tools now loaded and callable on your next step.")]
    pub(crate) loaded: Vec<LoadedTool>,
    #[field(
        description = "Tools that can be loaded and were not: matches past the most one search loads or far weaker than the best, best first, or every tool that can be loaded when `query` had no word to match or matched nothing; at most 40, and the summary counts the rest. Call one by name and it loads, or search with words that name it; absent when every match loaded."
    )]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) not_loaded: Vec<String>,
}

/// The most tools one worded search loads. A query that names a plugin or a
/// server matches every tool it has (a browser server has thirty), and each
/// tool loaded stays in every later request with its whole schema: a long list
/// costs tokens on every turn and a weak model picks from it poorly. The best
/// matches load (those scoring more than half of the best one, see [`find`])
/// and the rest are named.
pub(crate) const MAX_LOADED_PER_SEARCH: usize = 8;

/// The most tool names `not_loaded` holds, in every answer: with a hundred
/// tools hidden the whole list would pass the offload threshold and be spilled
/// to a file. The answer says how many are left out.
pub(crate) const MAX_NAMED: usize = 40;

/// `names` cut to [`MAX_NAMED`], and how many were left out.
pub(crate) fn capped_names(mut names: Vec<String>) -> (Vec<String>, usize) {
    let left_out = names.len().saturating_sub(MAX_NAMED);
    names.truncate(MAX_NAMED);
    (names, left_out)
}

/// The answer when no tool is left to load.
pub(crate) const NOTHING_TO_LOAD: &str =
    "No additional tools to load — everything is already available.";

/// The most bytes of a query a summary quotes: the summary is cut at
/// `MAX_SUMMARY_BYTES`, and what to do next comes after the query.
const MAX_QUOTED_QUERY: usize = 40;

/// Keep non-deferred tools plus any activated deferred tools; drop the rest.
pub(crate) fn retain_advertised(defs: &mut Vec<ToolDef>, active: &HashSet<String>) {
    defs.retain(|def| !def.deferred || active.contains(&def.name));
}

/// First sentence (or first ~100 chars) of a tool description — what the
/// discovery note shows so listing hidden tools stays cheap (the bulky part is
/// the parameter schema, which stays deferred until the tool is loaded).
/// Public so that a test of every tool's description reads the first sentence
/// as the note does and not through a copy of this rule.
#[must_use]
pub fn short_desc(description: &str) -> String {
    let first = description.split(". ").next().unwrap_or(description).trim();
    let first = first.strip_suffix('.').unwrap_or(first);
    const CAP: usize = 100;
    if first.chars().count() <= CAP {
        first.to_string()
    } else {
        // Cut at a word, not in the middle of one.
        let head: String = first.chars().take(CAP).collect();
        let ends_a_word = first[head.len()..].starts_with(char::is_whitespace);
        let at_word = match head.rfind(char::is_whitespace) {
            Some(at) if !ends_a_word => &head[..at],
            _ => head.as_str(),
        };
        format!("{}…", at_word.trim_end())
    }
}

/// The system-prompt note listing hidden tools by name + one-liner, or `None`
/// when nothing is hidden. Tools of one group ([`ToolDef::group`]) share one
/// line, `- a, b, c: what they do`, where the first of them would stand; every
/// other tool has a line of its own, `- name: its first sentence`.
pub(crate) fn discovery_note(hidden: &[CatalogEntry]) -> Option<String> {
    let hidden: Vec<&CatalogEntry> = hidden.iter().filter(|entry| entry.listed).collect();
    if hidden.is_empty() {
        return None;
    }
    // Each line: the names on it, and what it says of them.
    let mut lines: Vec<(Vec<&str>, String)> = Vec::new();
    let mut group_line: Vec<(&'static str, usize)> = Vec::new();
    for entry in hidden {
        let Some(group) = entry.group else {
            lines.push((vec![entry.name.as_str()], short_desc(&entry.description)));
            continue;
        };
        if let Some(&(_, at)) = group_line.iter().find(|(name, _)| *name == group) {
            lines[at].0.push(entry.name.as_str());
        } else {
            group_line.push((group, lines.len()));
            lines.push((vec![entry.name.as_str()], group.to_string()));
        }
    }
    let mut note = String::from(
        "More tools, not loaded yet: call one by name and it loads, or load several with \
         `search_tools`:\n",
    );
    for (names, says) in lines {
        note.push_str("- ");
        note.push_str(&names.join(", "));
        note.push_str(": ");
        note.push_str(&says);
        note.push('\n');
    }
    Some(note)
}

/// The tokens of a text: its lowercase runs of letters and digits. With `camel`
/// a lowercase letter followed by an uppercase one also ends a run, so
/// `takeScreenshot` is `take` and `screenshot`.
pub(crate) fn tokens(text: &str, camel: bool) -> Vec<String> {
    let mut found = Vec::new();
    let mut run = String::new();
    let mut after_lower = false;
    for ch in text.chars() {
        if !ch.is_alphanumeric() {
            if !run.is_empty() {
                found.push(std::mem::take(&mut run));
            }
            after_lower = false;
            continue;
        }
        if camel && ch.is_uppercase() && after_lower && !run.is_empty() {
            found.push(std::mem::take(&mut run));
        }
        run.extend(ch.to_lowercase());
        after_lower = ch.is_lowercase();
    }
    if !run.is_empty() {
        found.push(run);
    }
    found
}

/// The most words of a query that are used: the first distinct ones. The rest
/// are ignored, so a pasted file as the `query` costs no more than a sentence.
pub(crate) const MAX_QUERY_WORDS: usize = 16;

/// The words of a query: its tokens (a query is not split at camelCase, so
/// `GitHub` is `github`) of at least 3 characters, each once, the first
/// [`MAX_QUERY_WORDS`].
pub(crate) fn query_words(query: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for word in tokens(query, false) {
        if word.chars().count() >= 3 && !words.contains(&word) {
            words.push(word);
            if words.len() == MAX_QUERY_WORDS {
                break;
            }
        }
    }
    words
}

/// Why a query has no word to search with, when it has none.
pub(crate) enum NoWords {
    /// Nothing to search for: empty, blank, or no letter or digit in it.
    Empty,
    /// Words, all shorter than 3 characters.
    TooShort,
}

pub(crate) fn no_words(query: &str) -> Option<NoWords> {
    if !query_words(query).is_empty() {
        None
    } else if tokens(query, false).is_empty() {
        Some(NoWords::Empty)
    } else {
        Some(NoWords::TooShort)
    }
}

/// A query as a summary quotes it: at most `MAX_QUOTED_QUERY` bytes, the `…`
/// of a cut one included, cut at a character.
pub(crate) fn shown_query(query: &str) -> String {
    if query.len() <= MAX_QUOTED_QUERY {
        return query.to_string();
    }
    let end = query.floor_char_boundary(MAX_QUOTED_QUERY.saturating_sub('…'.len_utf8()));
    format!("{}…", &query[..end])
}

/// A hidden tool with the tokens a query is matched against.
struct Tokenized<'a> {
    entry: &'a CatalogEntry,
    /// The name's tokens, camelCase split: `mcp__chrome__list_pages` is `mcp`,
    /// `chrome`, `list`, `pages`.
    name: Vec<String>,
    /// The description's tokens.
    description: Vec<String>,
}

/// Whether a query word matches a token: equal once one trailing `s` is
/// dropped from each (`page`, `pages`), or, for a word of 4 or more characters,
/// a prefix of the token (`screen` is `screenshot`). Nothing else: no substring
/// of a token matches, so `use` is not in `use_skill`'s `skill` nor `web` in
/// `webp`.
pub(crate) fn word_matches(word: &str, token: &str) -> bool {
    let singular = |text: &'_ str| text.strip_suffix('s').unwrap_or(text).to_string();
    singular(word) == singular(token) || (word.chars().count() >= 4 && token.starts_with(word))
}

fn matches_any(word: &str, tokens: &[String]) -> bool {
    tokens.iter().any(|token| word_matches(word, token))
}

/// What a search found: the tools it loads, and the others that scored.
pub(crate) struct Found {
    pub(crate) loaded: Vec<CatalogEntry>,
    pub(crate) named: Vec<CatalogEntry>,
}

/// Search the hidden-tool catalog for a query.
///
/// An unlisted tool ([`ToolDef::unlisted`]) can only report that its capability
/// has nothing configured, so a worded search is not for it: it takes no part
/// in rules 1, 3 and 4 (no name or description tokens, and it is not counted in
/// the catalog's size), and only rule 2 loads it.
///
/// 1. Tokens: a name's are the lowercase runs of letters and digits of it, with
///    camelCase split; a description's the runs of it. A query's words are its
///    lowercase runs (not split at camelCase), those under 3 characters
///    dropped, the first [`MAX_QUERY_WORDS`] distinct ones kept. A word matches
///    a token by [`word_matches`], and nothing else matches, in a name either.
/// 2. An exact name wins: a query that, trimmed of whitespace and backticks, is
///    the name of a hidden tool, unlisted or not, loads that tool and nothing
///    else.
/// 3. A word is common when it matches (a name or a description token of) more
///    than half of the catalog; with fewer than two tools none is. A common
///    word such as "the" or "use" would otherwise reach nearly every tool, and
///    each tool loaded stays in every later request.
/// 4. A tool scores 2 for each word that matches one of its name tokens, else 1
///    for each that matches one of its description tokens. Only the words that
///    are not common count; if no tool scores, the common words count again, by
///    name tokens only (so a server's name alone still finds its tools).
/// 5. The tools whose score is more than half of the best load, best first, at
///    most [`MAX_LOADED_PER_SEARCH`]. Every other tool that scored is named.
pub(crate) fn find(cat: &[CatalogEntry], query: &str) -> Found {
    let exact = query.trim_matches(|ch: char| ch.is_whitespace() || ch == '`');
    if let Some(entry) = cat.iter().find(|candidate| candidate.name == exact) {
        return Found {
            loaded: vec![entry.clone()],
            named: Vec::new(),
        };
    }
    let words = query_words(query);
    // An unlisted tool takes no part in word matching, nor in the catalog's size.
    let tools: Vec<Tokenized> = cat
        .iter()
        .filter(|entry| entry.listed)
        .map(|entry| Tokenized {
            entry,
            name: tokens(&entry.name, true),
            description: tokens(&entry.description, false),
        })
        .collect();
    let is_common = |word: &str| {
        tools.len() >= 2
            && tools
                .iter()
                .filter(|tool| {
                    matches_any(word, &tool.name) || matches_any(word, &tool.description)
                })
                .count()
                * 2
                > tools.len()
    };
    let (common, plain): (Vec<&String>, Vec<&String>) =
        words.iter().partition(|word| is_common(word));

    let score = |tool: &Tokenized, words: &[&String], names_only: bool| -> usize {
        words
            .iter()
            .map(|word| {
                if matches_any(word, &tool.name) {
                    2
                } else {
                    usize::from(!names_only && matches_any(word, &tool.description))
                }
            })
            .sum()
    };
    let rank = |words: &[&String], names_only: bool| -> Vec<(usize, &CatalogEntry)> {
        let mut scored: Vec<(usize, &CatalogEntry)> = tools
            .iter()
            .map(|tool| (score(tool, words, names_only), tool.entry))
            .filter(|(score, _)| *score > 0)
            .collect();
        // Stable: equal scores keep the catalog's order.
        scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        scored
    };
    let mut scored = rank(&plain, false);
    if scored.is_empty() {
        scored = rank(&common, true);
    }

    let best = scored.first().map_or(0, |(score, _)| *score);
    let strong = scored
        .iter()
        .take_while(|(score, _)| score * 2 > best)
        .count()
        .min(MAX_LOADED_PER_SEARCH);
    let named = scored.split_off(strong);
    Found {
        loaded: scored.into_iter().map(|(_, entry)| entry.clone()).collect(),
        named: named.into_iter().map(|(_, entry)| entry.clone()).collect(),
    }
}
