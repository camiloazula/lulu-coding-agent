//! The rules read from a file's tokens, so comments and string literals never
//! count: rule numbers in names, raw key matching in the app, poisoned locks
//! taken back by hand, char-boundary checks, inner `#![allow]`, and the
//! `#[expect]`s that silence a limit of the code standard.

use proc_macro2::{Delimiter, TokenStream, TokenTree};

/// The code standard's limits a `#[expect(clippy::…)]` can silence: each is
/// counted per file as a limit of its own, so a new exception fails the test.
pub(crate) const STANDARD_LINTS: &[&str] = &[
    "too_many_lines",
    "too_many_arguments",
    "fn_params_excessive_bools",
    "min_ident_chars",
    "many_single_char_names",
    "wildcard_imports",
];

/// The keywords after which a bare rule number (`mod r11;`, `const r12`) is
/// a declaration rather than a local binding such as `let r1`.
const DECLARING: &[&str] = &[
    "mod", "fn", "const", "static", "struct", "enum", "type", "trait",
];

/// What one file's tokens count, per rule.
#[derive(Debug, Default)]
pub(crate) struct TokenCounts {
    pub(crate) rule_numbers: usize,
    pub(crate) raw_keys: usize,
    pub(crate) poison_recoveries: usize,
    pub(crate) char_boundaries: usize,
    pub(crate) inner_allows: usize,
    /// `(lint, count)` for each of [`STANDARD_LINTS`] that is silenced.
    pub(crate) expects: Vec<(&'static str, usize)>,
}

/// Counts every token rule over `stream`. Raw key matching is counted only
/// when `count_keys` (an app production file other than the keymap), and
/// then outside `#[cfg(test)]` items.
pub(crate) fn count(stream: &TokenStream, count_keys: bool) -> TokenCounts {
    let mut counts = TokenCounts::default();
    let mut expects = vec![0; STANDARD_LINTS.len()];
    let mut levels = Vec::new();
    collect_levels(stream.clone(), false, &mut levels);
    for level in &levels {
        counts.rule_numbers += rule_numbers(level);
        counts.poison_recoveries += poison_recoveries(level);
        counts.char_boundaries += level
            .iter()
            .filter(|tree| is_ident(tree, "is_char_boundary"))
            .count();
        count_attributes(level, &mut counts.inner_allows, &mut expects);
    }
    if count_keys {
        let mut production = Vec::new();
        collect_levels(stream.clone(), true, &mut production);
        counts.raw_keys = production.iter().map(|level| raw_keys(level)).sum();
    }
    counts.expects = STANDARD_LINTS
        .iter()
        .zip(expects)
        .filter(|(_, found)| *found > 0)
        .map(|(lint, found)| (*lint, found))
        .collect();
    counts
}

/// Every nesting level of `stream` as its own token list, the outermost
/// first. With `skip_tests`, a `#[cfg(test)]` item is left out, up to and
/// including its `{ … }` body or its `;`.
fn collect_levels(stream: TokenStream, skip_tests: bool, out: &mut Vec<Vec<TokenTree>>) {
    let all: Vec<TokenTree> = stream.into_iter().collect();
    let mut level = Vec::with_capacity(all.len());
    let mut at = 0;
    while at < all.len() {
        if skip_tests && is_cfg_test_attribute(&all, at) {
            at += 2;
            while at < all.len() && !ends_item(&all[at]) {
                at += 1;
            }
            at += 1;
            continue;
        }
        level.push(all[at].clone());
        at += 1;
    }
    let groups: Vec<TokenStream> = level
        .iter()
        .filter_map(|tree| match tree {
            TokenTree::Group(group) => Some(group.stream()),
            _ => None,
        })
        .collect();
    out.push(level);
    for group in groups {
        collect_levels(group, skip_tests, out);
    }
}

/// Whether `#[cfg(test)]` starts at `at`.
fn is_cfg_test_attribute(all: &[TokenTree], at: usize) -> bool {
    is_punct(&all[at], '#')
        && all.get(at + 1).is_some_and(|tree| match tree {
            TokenTree::Group(group) if group.delimiter() == Delimiter::Bracket => {
                group.stream().to_string().replace(' ', "") == "cfg(test)"
            }
            _ => false,
        })
}

/// Whether `tree` ends an item: its `{ … }` body or a `;`.
fn ends_item(tree: &TokenTree) -> bool {
    match tree {
        TokenTree::Group(group) => group.delimiter() == Delimiter::Brace,
        other => is_punct(other, ';'),
    }
}

fn is_ident(tree: &TokenTree, name: &str) -> bool {
    matches!(tree, TokenTree::Ident(ident) if ident == name)
}

fn is_punct(tree: &TokenTree, expected: char) -> bool {
    matches!(tree, TokenTree::Punct(punct) if punct.as_char() == expected)
}

fn ident_name(tree: &TokenTree) -> Option<String> {
    match tree {
        TokenTree::Ident(ident) => Some(ident.to_string()),
        _ => None,
    }
}

/// A rule number: `r` or `R` and one or two digits (`r11`).
pub(crate) fn is_rule_number(word: &str) -> bool {
    let mut chars = word.chars();
    matches!(chars.next(), Some('r' | 'R'))
        && (1..=2).contains(&chars.as_str().len())
        && chars.all(|digit| digit.is_ascii_digit())
}

/// A name that carries a rule number as one of its `_` words beside
/// others (`r11_feedback`, `R11_MAX_SPANS`), or a bare rule number right
/// after a declaring keyword (`mod r12`, `const r12`). A bare `r1` bound by
/// `let` is a local name, not a reference to a rule.
fn rule_numbers(level: &[TokenTree]) -> usize {
    level
        .iter()
        .enumerate()
        .filter(|(at, tree)| {
            let Some(name) = ident_name(tree) else {
                return false;
            };
            let words: Vec<&str> = name.split('_').collect();
            if words.len() > 1 {
                return words.iter().any(|word| is_rule_number(word));
            }
            is_rule_number(&name)
                && at.checked_sub(1).is_some_and(|before| {
                    DECLARING
                        .iter()
                        .any(|keyword| is_ident(&level[before], keyword))
                })
        })
        .count()
}

/// A key read raw, outside the keymap: `.key.as_str()`, `.key == "…"`
/// (or `!=`), and any `.key_char`.
fn raw_keys(level: &[TokenTree]) -> usize {
    (0..level.len())
        .filter(|&at| {
            if !is_punct(&level[at], '.') {
                return false;
            }
            let next = |offset: usize| level.get(at + offset);
            if next(1).is_some_and(|tree| is_ident(tree, "key_char")) {
                return true;
            }
            if !next(1).is_some_and(|tree| is_ident(tree, "key")) {
                return false;
            }
            let as_str = next(2).is_some_and(|tree| is_punct(tree, '.'))
                && next(3).is_some_and(|tree| is_ident(tree, "as_str"));
            let compared = next(2).is_some_and(|tree| is_punct(tree, '=') || is_punct(tree, '!'))
                && next(3).is_some_and(|tree| is_punct(tree, '='))
                && next(4).is_some_and(
                    |tree| matches!(tree, TokenTree::Literal(literal) if literal.to_string().starts_with('"')),
                );
            as_str || compared
        })
        .count()
}

/// A poisoned lock's guard taken back by hand: `PoisonError::into_inner`,
/// `unwrap_or_else(|e| e.into_inner())` (or `|e| { e.into_inner() }`), and
/// `Poisoned(p) => p.into_inner()` or `Err(p) => p.into_inner()`.
fn poison_recoveries(level: &[TokenTree]) -> usize {
    (0..level.len())
        .filter(|&at| {
            let tree = &level[at];
            let path = is_ident(tree, "PoisonError")
                && level.get(at + 1).is_some_and(|tree| is_punct(tree, ':'))
                && level.get(at + 2).is_some_and(|tree| is_punct(tree, ':'))
                && level
                    .get(at + 3)
                    .is_some_and(|tree| is_ident(tree, "into_inner"));
            let closure = is_ident(tree, "unwrap_or_else")
                && level.get(at + 1).is_some_and(|tree| match tree {
                    TokenTree::Group(group) => is_recovering_closure(group.stream()),
                    _ => false,
                });
            let arm = is_punct(tree, '=') && recovers_in_arm(level, at);
            path || closure || arm
        })
        .count()
}

/// `Poisoned(p) => p.into_inner()` or `Err(p) => p.into_inner()`, with the
/// `=>` at `at`, the pattern bare or nested (`Err(TryLockError::Poisoned(p))`).
fn recovers_in_arm(level: &[TokenTree], at: usize) -> bool {
    let Some(rest) = level.get(at..at + 5) else {
        return false;
    };
    let Some(bound) = ident_name(&rest[2]) else {
        return false;
    };
    let takes_back =
        is_punct(&rest[1], '>') && is_punct(&rest[3], '.') && is_ident(&rest[4], "into_inner");
    let Some(TokenTree::Group(pattern)) = at.checked_sub(1).map(|before| &level[before]) else {
        return false;
    };
    let inside = pattern.stream().to_string().replace(' ', "");
    let variant = at
        .checked_sub(2)
        .and_then(|before| ident_name(&level[before]));
    let binds_directly = matches!(variant.as_deref(), Some("Poisoned" | "Err")) && inside == bound;
    takes_back && (binds_directly || inside.ends_with(&format!("Poisoned({bound})")))
}

/// `|e| e.into_inner()` or `|e| { e.into_inner() }`, the whole argument.
fn is_recovering_closure(stream: TokenStream) -> bool {
    let trees: Vec<TokenTree> = stream.into_iter().collect();
    let Some(TokenTree::Ident(bound)) = trees.get(1) else {
        return false;
    };
    let Some(rest) = trees.get(3..) else {
        return false;
    };
    let body: Vec<TokenTree> = match rest {
        [TokenTree::Group(block)] if block.delimiter() == Delimiter::Brace => {
            block.stream().into_iter().collect()
        }
        body => body.to_vec(),
    };
    is_punct(&trees[0], '|')
        && is_punct(&trees[2], '|')
        && body.len() == 4
        && is_ident(&body[0], &bound.to_string())
        && is_punct(&body[1], '.')
        && is_ident(&body[2], "into_inner")
        && matches!(&body[3], TokenTree::Group(call) if call.stream().is_empty())
}

/// Inner `#![allow(…)]`s, and the [`STANDARD_LINTS`] that an `expect` or
/// `allow` attribute (inner, outer, or inside a `cfg_attr`) silences.
fn count_attributes(level: &[TokenTree], inner_allows: &mut usize, expects: &mut [usize]) {
    for at in 0..level.len() {
        if !is_punct(&level[at], '#') {
            continue;
        }
        let inner = level.get(at + 1).is_some_and(|tree| is_punct(tree, '!'));
        let Some(TokenTree::Group(attribute)) = level.get(at + 1 + usize::from(inner)) else {
            continue;
        };
        if attribute.delimiter() != Delimiter::Bracket {
            continue;
        }
        let body: Vec<TokenTree> = attribute.stream().into_iter().collect();
        if inner && body.first().is_some_and(|tree| is_ident(tree, "allow")) {
            *inner_allows += 1;
        }
        silenced_lints(&body, expects);
    }
}

/// Adds each `clippy::<lint>` of [`STANDARD_LINTS`] named in an `expect(…)`
/// or `allow(…)` within `body`.
fn silenced_lints(body: &[TokenTree], expects: &mut [usize]) {
    for (at, tree) in body.iter().enumerate() {
        let silencing = is_ident(tree, "expect") || is_ident(tree, "allow");
        let Some(TokenTree::Group(list)) = body.get(at + 1).filter(|_| silencing) else {
            if let TokenTree::Group(group) = tree {
                let nested: Vec<TokenTree> = group.stream().into_iter().collect();
                silenced_lints(&nested, expects);
            }
            continue;
        };
        let names: Vec<TokenTree> = list.stream().into_iter().collect();
        for window in names.windows(4) {
            if !(is_ident(&window[0], "clippy")
                && is_punct(&window[1], ':')
                && is_punct(&window[2], ':'))
            {
                continue;
            }
            let Some(lint) = ident_name(&window[3]) else {
                continue;
            };
            if let Some(slot) = STANDARD_LINTS.iter().position(|known| *known == lint) {
                expects[slot] += 1;
            }
        }
    }
}
