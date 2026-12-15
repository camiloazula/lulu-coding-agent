use std::path::Path;

use capabilities_core::ToolCode;
use serde_json::Value;

use crate::ledger::reads::{Miss, MissPart};
use crate::limits::shown_name;
use crate::result_parse::parse_tool_response;
use crate::rules::unread_spill::{norm_at, strip_line_suffix};
use crate::shell_line::program_of;
use capabilities_core::ShellLine;

/// What a `read` that failed as not found says about the files that are
/// there, from its error text.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct NotFound {
    /// Paths the error suggested: close names, or the module it names.
    pub(crate) suggested: Vec<String>,
    /// The folder the error listed, if it listed one.
    pub(crate) folder: Option<String>,
}

/// The not-found result of a `read`: the error envelope with summary `file
/// not found`, and what its `error` offers. `None` for any other result.
pub(crate) fn parse_not_found(result: &str) -> Option<NotFound> {
    let envelope = parse_tool_response(result)?;
    if envelope.code != ToolCode::Error || !envelope.summary.eq_ignore_ascii_case("file not found")
    {
        return None;
    }
    let error = envelope.error.unwrap_or_default();
    let mut found = NotFound::default();
    if error.contains("Similar names in that folder:") || error.contains("is there. Read that.") {
        found.suggested = debug_strings(&error)
            .into_iter()
            .map(|name| name.trim_end_matches('/').to_string())
            .collect();
    } else if let Some(at) = error
        .find("The nearest folder there, ")
        .map(|at| at + "The nearest folder there, ".len())
        .or_else(|| {
            error
                .find("no close name. ")
                .map(|at| at + "no close name. ".len())
        })
    {
        found.folder = debug_strings(&error[at..])
            .into_iter()
            .next()
            .map(|name| name.trim_end_matches('/').to_string());
    }
    Some(found)
}

/// The `data.path` of a successful `read` result: the file actually read,
/// which is not the asked one when a missing module's twin was read.
pub(crate) fn read_path(result: &str) -> Option<String> {
    let value: Value = serde_json::from_str(result).ok()?;
    value
        .get("data")?
        .get("path")?
        .as_str()
        .filter(|path| !path.is_empty())
        .map(str::to_string)
}

/// The Debug-quoted strings of `text` (`"a.rs", "b/"`), in order, unescaped.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn debug_strings(text: &str) -> Vec<String> {
    let mut strings = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut current = String::new();
        let mut closed = false;
        while let Some(c) = chars.next() {
            match c {
                '"' => {
                    closed = true;
                    break;
                }
                '\\' => match chars.next() {
                    Some('n') => current.push('\n'),
                    Some('t') => current.push('\t'),
                    Some(other) => current.push(other),
                    None => break,
                },
                other => current.push(other),
            }
        }
        if closed {
            strings.push(current);
        }
    }
    strings
}

/// Phrases that say a file is not there, in lowercase with straight quotes.
/// An answer, or a sentence of it, that holds one has said so and is not held
/// to the missing-file rule for it.
const SAYS_MISSING: [&str; 29] = [
    "not found",
    "not exist",
    "n't exist",
    "no such file",
    "no file",
    "there is no",
    "there's no",
    "there isn't",
    "isn't there",
    "is not there",
    "not there",
    "isn't present",
    "is not present",
    "not present",
    "missing",
    "absent",
    "removed",
    "deleted",
    "renamed",
    "moved",
    "no longer",
    "has no",
    "lacks",
    "doesn't have",
    "does not have",
    "could not find",
    "couldn't find",
    "cannot find",
    "can't find",
];

/// Whether `text` says a file is not there: "not found", "does not exist",
/// "there is no", "is missing", "was renamed" and the like.
pub(crate) fn says_missing(text: &str) -> bool {
    let text = text.to_lowercase().replace(['\u{2019}', '\u{2018}'], "'");
    SAYS_MISSING.iter().any(|phrase| text.contains(phrase))
}

/// Words that make a sentence one about a file to be made, not one there:
/// `create`, `creates`, `created`, `creating` (any word that starts `creat`)
/// and these.
const CREATION_WORDS: [&str; 4] = ["add", "adds", "added", "adding"];

/// Phrases of the same kind, in lowercase.
const CREATION_PHRASES: [&str; 4] = ["new file", "should be added", "to be added", "would go in"];

/// Whether `sentence` proposes making the file (`create src/views.rs`, `add a
/// new file`, `it would go in src/views.rs`): a file that is not there yet is
/// no claim that it is.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn proposes_creation(sentence: &str) -> bool {
    let lower = sentence.to_lowercase();
    CREATION_PHRASES.iter().any(|phrase| lower.contains(phrase))
        || lower
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| word.starts_with("creat") || CREATION_WORDS.contains(&word))
}

/// Verbs that say what a file holds, in lowercase. A sentence that names the
/// missing file and has one of these presents it as existing content, as does
/// `has a`, `has an` or `has the` (and, by [`Mention`], a `path:line`
/// citation, `in <path>, ...` and `<path> is where`).
const CONTENT_VERBS: [&str; 6] = [
    "defines",
    "contains",
    "declares",
    "implements",
    "exports",
    "holds",
];

/// Whether the lowercase `words` of a sentence hold a content verb.
fn has_content_verb(words: &[&str]) -> bool {
    words.iter().any(|word| CONTENT_VERBS.contains(word))
        || words
            .windows(2)
            .any(|pair| pair[0] == "has" && matches!(pair[1], "a" | "an" | "the"))
}

/// The sentences of `text`: cut at a line break, a `;`, and a `.` `!` or `?`
/// followed by a space or the end, so a dot inside a file name never cuts.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn sentences(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let ends = match c {
            '\n' | ';' => true,
            '.' | '!' | '?' => chars.peek().is_none_or(|(_, next)| next.is_whitespace()),
            _ => false,
        };
        if ends {
            parts.push(&text[start..at]);
            start = at + c.len_utf8();
        }
    }
    parts.push(&text[start..]);
    parts
}

/// One place a sentence names a file.
struct Mention<'a> {
    /// The sentence up to the name.
    before: &'a str,
    /// The sentence after the name.
    after: &'a str,
    /// The name carries a line number (`src/views.rs:12`).
    line: bool,
}

impl Mention<'_> {
    /// Whether the mention presents the file as there with content: it cites a
    /// line, or reads `in <path>, ...` or `<path> is where ...`.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn presents_content(&self) -> bool {
        let quotes = ['`', '\'', '"', ')'];
        let after = self.after.trim_start_matches(quotes);
        let in_path = self
            .before
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .rfind(|word| !word.is_empty())
            == Some("in");
        self.line
            || (in_path && after.starts_with(','))
            || after.trim_start().to_lowercase().starts_with("is where")
    }
}

/// The places `sentence` names the file at `normalized` (absolute, as the
/// ledger keys it): a word of it is a path that lands there, spelled relative
/// to `workspace` or absolute, with or without a `:line` after it.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn mentions<'a>(sentence: &'a str, normalized: &str, workspace: &Path) -> Vec<Mention<'a>> {
    let is_break = |c: char| c.is_whitespace() || "`'\"()[]{}<>,;*".contains(c);
    let mut spans = Vec::new();
    let mut start = None;
    for (at, c) in sentence.char_indices() {
        if is_break(c) {
            spans.extend(start.take().map(|start| (start, at)));
        } else if start.is_none() {
            start = Some(at);
        }
    }
    spans.extend(start.map(|start| (start, sentence.len())));
    spans
        .into_iter()
        .filter_map(|(start, end)| {
            let word = sentence[start..end].trim_end_matches(['.', ':', ',', '!', '?']);
            let path = strip_line_suffix(word);
            (!path.is_empty() && norm_at(path, workspace) == normalized).then_some(Mention {
                before: &sentence[..start],
                after: &sentence[end..],
                line: path.len() != word.len(),
            })
        })
        .collect()
}

/// Whether `sentence` describes the file at `normalized` as if it were there:
/// it names it, does not say it is missing nor propose making it, and
/// presents it as existing content (a `path:line` citation, `in <path>, ...`,
/// `<path> is where ...`, or a content verb ([`CONTENT_VERBS`], `has a`)).
/// `There is no src/views.rs` and `Create src/views.rs` do not; `src/views.rs
/// defines render` does.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn describes(sentence: &str, normalized: &str, workspace: &Path) -> bool {
    let mentions = mentions(sentence, normalized, workspace);
    if mentions.is_empty() || says_missing(sentence) || proposes_creation(sentence) {
        return false;
    }
    let lower = sentence.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    has_content_verb(&words) || mentions.iter().any(Mention::presents_content)
}

/// Whether some sentence of `answer` names the missing file and proposes making
/// it: the answer takes the file as not there yet.
fn proposes_making(answer: &str, miss: &Miss, workspace: &Path) -> bool {
    sentences(answer).into_iter().any(|sentence| {
        proposes_creation(sentence) && !mentions(sentence, &miss.normalized, workspace).is_empty()
    })
}

/// A folder that a shell line lists, as the line spells it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Listed {
    /// The folder, absolute and normalized.
    pub(crate) folder: String,
    /// Whether the listing goes into the folders below it (`find`, `tree`,
    /// `fd`, `ls -R`).
    pub(crate) recursive: bool,
}

/// The folders the `bash` line `command` lists, when run in `cwd`: a simple
/// command of `ls`, `find`, `tree` or `fd` and the folder operands it names
/// (or `cwd` without any; `fd` takes its pattern first). A line this
/// tokenizer does not model lists nothing, and after a `cd` only an absolute
/// operand counts: a relative one is no longer relative to `cwd`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn listed_folders(command: &str, cwd: &Path) -> Vec<Listed> {
    let line = ShellLine::parse(command);
    if line.unmodelled {
        return Vec::new();
    }
    let mut listed = Vec::new();
    for words in &line.commands {
        let Some((program, args)) = program_of(words) else {
            continue;
        };
        let operands: Vec<&str> = match program {
            "find" => args
                .iter()
                .map(String::as_str)
                .take_while(|arg| !arg.starts_with(['-', '(', '!']))
                .collect(),
            "ls" | "tree" | "fd" => args
                .iter()
                .map(String::as_str)
                .filter(|arg| !arg.starts_with('-'))
                .filter(|arg| program != "tree" || !arg.bytes().all(|b| b.is_ascii_digit()))
                .skip(usize::from(program == "fd"))
                .collect(),
            _ => continue,
        };
        let recursive = match program {
            "ls" => args.iter().any(|arg| {
                arg == "--recursive"
                    || (arg.starts_with('-') && !arg.starts_with("--") && arg.contains('R'))
            }),
            _ => true,
        };
        let mut folders: Vec<String> = Vec::new();
        if operands.is_empty() {
            if !line.moves {
                folders.push(norm_at(".", cwd));
            }
        } else {
            folders.extend(
                operands
                    .into_iter()
                    .filter(|operand| !line.moves || Path::new(operand).is_absolute())
                    .map(|operand| norm_at(operand, cwd)),
            );
        }
        listed.extend(
            folders
                .into_iter()
                .map(|folder| Listed { folder, recursive }),
        );
    }
    listed
}

/// What the missing-file rule sends back, and the part of the miss it counts as
/// answered once sent.
pub(crate) struct Bounce {
    /// The feedback to the model.
    pub(crate) feedback: String,
    /// The normalized path of the miss and the part that bounced: each part
    /// bounces once per miss and no more.
    pub(crate) bounced: (String, MissPart),
}

/// The missing-file check of `answer` against the reads this turn found
/// missing. Both parts need a positive record of a failed `read`, and a file
/// that is there now (made by a shell line, say) is not a missing one. Each
/// part bounces at most once per miss: an answer the model sends again is
/// accepted.
///
/// (a) A miss that nothing since looked into (not the asked path, a path the
/// error suggested, a folder of it, a `read`, search or listing under it) and
/// an answer that does not say the file is not there. For a miss in the
/// workspace the feedback says what to read and the way out; for a miss
/// outside every workspace root it says only to say in the answer that the
/// file is not there, because reading a folder out there is a permission
/// question the model must not be sent into.
/// (b) An answer that names a file whose read found nothing in a sentence that
/// presents it as there ([`describes`]) and no read of it has succeeded since.
pub(crate) async fn missing_file_feedback(
    answer: &str,
    misses: &[Miss],
    workspace: &Path,
) -> Option<Bounce> {
    let mut open = Vec::new();
    for miss in misses.iter().filter(|miss| !miss.found) {
        let path = Path::new(&miss.normalized);
        let there = path.is_absolute() && tokio::fs::try_exists(path).await.unwrap_or(false);
        if !there {
            open.push(miss);
        }
    }
    if let Some(miss) = open.iter().find(|miss| !miss.looked && !miss.bounced) {
        if !says_missing(answer) && !proposes_making(answer, miss, workspace) {
            let asked = shown_name(&miss.asked);
            let feedback = if miss.inside {
                let look = shown_name(&miss.look_at);
                format!(
                    "`{asked}` was not found, and you have not looked at `{look}`. `read` it, \
                     or say in your answer that `{asked}` is not there."
                )
            } else {
                format!(
                    "`{asked}` was not found. Say in your answer that `{asked}` is not there; \
                     do not describe it."
                )
            };
            return Some(Bounce {
                feedback,
                bounced: (miss.normalized.clone(), MissPart::Unlooked),
            });
        }
    }
    for miss in open.iter().filter(|miss| !miss.cited_bounced) {
        let cited = sentences(answer)
            .into_iter()
            .any(|sentence| describes(sentence, &miss.normalized, workspace));
        if cited {
            return Some(Bounce {
                feedback: format!(
                    "Your answer describes `{}`, but your `read` of it found no file. Say that it \
                     is not there, or `read` the file that is.",
                    shown_name(&miss.asked)
                ),
                bounced: (miss.normalized.clone(), MissPart::Cited),
            });
        }
    }
    None
}
