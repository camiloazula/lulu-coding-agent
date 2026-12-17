//! Brace lists and globs in a search's words: written out, and matched
//! against the names of other checkouts.

/// The most words one word is expanded to ([`expand_braces`]).
const MAX_ALTERNATIVES: usize = 64;

/// `word` with its first brace list written out: the text before it, one of
/// its alternatives, and the text after. `None` when it has none (`{}` and
/// `{x}` are no list).
fn first_braces(word: &str) -> Option<(&str, Vec<&str>, &str)> {
    let mut from = 0;
    while let Some(open) = word[from..].find('{').map(|at| at + from) {
        let mut depth = 0usize;
        let mut cuts = vec![open];
        for (at, letter) in word[open..].char_indices().map(|(at, ch)| (at + open, ch)) {
            match letter {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        cuts.push(at);
                        if cuts.len() > 2 {
                            let alternatives = cuts
                                .windows(2)
                                .map(|pair| &word[pair[0] + 1..pair[1]])
                                .collect();
                            return Some((&word[..open], alternatives, &word[at + 1..]));
                        }
                        break;
                    }
                }
                ',' if depth == 1 => cuts.push(at),
                _ => {}
            }
        }
        from = open + 1;
    }
    None
}

/// The words a shell makes of `word` by brace expansion (`{a,b}` is `a` and
/// `b`, lists nest and sit anywhere in the word), or `None` when that is more
/// than [`MAX_ALTERNATIVES`].
fn expand_braces(word: &str) -> Option<Vec<String>> {
    let mut words = vec![word.to_string()];
    loop {
        let mut next = Vec::new();
        let mut changed = false;
        for item in &words {
            match first_braces(item) {
                Some((before, alternatives, after)) => {
                    changed = true;
                    next.extend(
                        alternatives
                            .into_iter()
                            .map(|alternative| format!("{before}{alternative}{after}")),
                    );
                }
                None => next.push(item.clone()),
            }
        }
        if next.len() > MAX_ALTERNATIVES {
            return None;
        }
        words = next;
        if !changed {
            return Some(words);
        }
    }
}

/// Whether one of `words` names `path`, or a folder above it, the way an
/// exclusion does: a run of its folders, written plain or with a glob, after
/// `!`, `./`, `*/`, a trailing `/*` or `/**` and an `option=` prefix are taken
/// off, a `\` taken out (`'\.claude'` in a regular expression) and a brace
/// list (`--exclude-dir={.git,.claude}`) written out. A word that is not an
/// exclusion but names the same folders (`grep -r worktrees .`) counts too: it
/// leaves a note out, which is the safe side, as does a brace list too long to
/// write out.
pub(super) fn left_out(words: &[&str], path: &str) -> bool {
    let parts: Vec<&str> = path
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    words.iter().any(|word| {
        let Some(alternatives) = expand_braces(&word.replace('\\', "")) else {
            return true;
        };
        alternatives
            .iter()
            .any(|alternative| names_part_of(alternative, &parts))
    })
}

/// Whether the one `word` names a run of `parts` ([`left_out`]).
fn names_part_of(word: &str, parts: &[&str]) -> bool {
    let word = match word.split_once('=') {
        Some((option, value)) if option.starts_with('-') => value,
        _ => word,
    };
    let mut word = word.trim_start_matches('!');
    loop {
        let trimmed = word
            .strip_prefix("./")
            .or_else(|| word.strip_prefix("*/"))
            .or_else(|| word.strip_prefix("**/"))
            .or_else(|| word.strip_suffix("/**"))
            .or_else(|| word.strip_suffix("/*"))
            .or_else(|| word.strip_suffix('/'));
        match trimmed {
            Some(shorter) => word = shorter,
            None => break,
        }
    }
    let named: Vec<&str> = word
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    !named.is_empty()
        && parts.windows(named.len()).any(|run| {
            run.iter()
                .zip(&named)
                .all(|(part, pattern)| glob_matches(pattern, part))
        })
}

/// Whether `text` is `pattern`, where `*` stands for any run of characters and
/// `?` for any one.
pub(super) fn glob_matches(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    // `reach[j]`: the first `i` characters of the pattern match the first `j` of the text.
    let mut reach = vec![false; text.len() + 1];
    reach[0] = true;
    for &wanted in &pattern {
        let mut next = vec![false; text.len() + 1];
        next[0] = wanted == '*' && reach[0];
        for at in 1..=text.len() {
            next[at] = match wanted {
                '*' => next[at - 1] || reach[at],
                '?' => reach[at - 1],
                other => reach[at - 1] && text[at - 1] == other,
            };
        }
        reach = next;
    }
    reach[text.len()]
}
