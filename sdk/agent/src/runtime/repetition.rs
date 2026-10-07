//! Spotting a reply that has started to repeat itself while it streams (#207).
//!
//! A weak local model sometimes says one paragraph again and again, word for
//! word, until the length limit ends it (the 2026-10-04 session). The rule is
//! on lines, the unit such a loop is made of: a line of prose the reply has
//! already said twice is a loop on its third copy.
//!
//! The thresholds are set against real long prose: the repository's own
//! markdown (every `.md` file) is fed through the watch and must never trip it
//! (see the corpus test), and a line short enough to be a heading, a bullet or
//! a label is never counted. A loop that never ends a line is not caught; the
//! length limit still ends it.

use std::collections::HashMap;

/// A line with fewer non-space characters than this may repeat freely: a
/// heading, a bullet, a table cell, a `}`.
const MIN_LINE_CHARS: usize = 60;

/// The copy of a line at which the reply is a loop: the first is the model
/// saying it, the second may be it quoting itself, the third is a loop.
const LOOP_AT: usize = 3;

/// How often a line has been said, and where its second copy began.
struct Said {
    copies: usize,
    second_at: usize,
}

/// Feeds on the text deltas of one stream, in order, and says when the reply
/// has become a loop.
#[derive(Default)]
pub(super) struct RepeatWatch {
    /// The line being streamed, up to its newline.
    line: String,
    /// Where that line began in the reply, in bytes.
    line_at: usize,
    /// Bytes of the reply seen so far.
    seen_bytes: usize,
    /// Inside a fenced code block, where lines repeat for good reasons.
    in_fence: bool,
    said: HashMap<String, Said>,
}

impl RepeatWatch {
    /// Take the next piece of the reply. `Some(keep)` once the reply is a
    /// loop: the first `keep` bytes of it are the reply without the loop (they
    /// end where the line's second copy began).
    pub(super) fn feed(&mut self, delta: &str) -> Option<usize> {
        for ch in delta.chars() {
            self.seen_bytes += ch.len_utf8();
            if ch == '\n' {
                if let Some(keep) = self.end_line() {
                    return Some(keep);
                }
            } else {
                self.line.push(ch);
            }
        }
        None
    }

    fn end_line(&mut self) -> Option<usize> {
        let line = std::mem::take(&mut self.line);
        let at = std::mem::replace(&mut self.line_at, self.seen_bytes);
        let line = line.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            self.in_fence = !self.in_fence;
            return None;
        }
        // Code and table rows repeat on purpose.
        if self.in_fence || line.starts_with('|') {
            return None;
        }
        let words = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if words.chars().filter(|ch| !ch.is_whitespace()).count() < MIN_LINE_CHARS {
            return None;
        }
        let said = self.said.entry(words).or_insert(Said {
            copies: 0,
            second_at: 0,
        });
        said.copies += 1;
        if said.copies == 2 {
            said.second_at = at;
        }
        (said.copies >= LOOP_AT).then_some(said.second_at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARAGRAPH: &str = "The configuration file is read once at startup and never reloaded, so a change needs a restart.";

    /// The reply, fed in pieces of `step` characters; where it became a loop.
    fn loops_at(reply: &str, step: usize) -> Option<usize> {
        let mut watch = RepeatWatch::default();
        let chars: Vec<char> = reply.chars().collect();
        chars
            .chunks(step)
            .find_map(|piece| watch.feed(&piece.iter().collect::<String>()))
    }

    /// The loop in the shape the 2026-10-04 session had: a paragraph said
    /// again and again after the reply had made its point.
    fn looping_reply() -> String {
        format!(
            "Here is the answer.\n\n{PARAGRAPH}\n\n{PARAGRAPH}\n\n{PARAGRAPH}\n\n{PARAGRAPH}\n\n"
        )
    }

    /// A paragraph said a third time is a loop, and what is kept is the reply
    /// up to the second copy.
    #[test]
    fn a_paragraph_said_a_third_time_is_a_loop() {
        let reply = looping_reply();
        let keep = loops_at(&reply, reply.len()).expect("a loop");
        assert_eq!(
            &reply[..keep],
            format!("Here is the answer.\n\n{PARAGRAPH}\n\n")
        );
    }

    /// Where the pieces break does not change the verdict.
    #[test]
    fn the_verdict_does_not_depend_on_how_the_reply_is_cut_into_pieces() {
        let reply = looping_reply();
        let whole = loops_at(&reply, reply.len());
        assert!(whole.is_some());
        for step in [1, 2, 7, 64] {
            assert_eq!(loops_at(&reply, step), whole, "pieces of {step}");
        }
    }

    /// The model may quote itself once: two copies are not a loop.
    #[test]
    fn a_paragraph_said_twice_is_not_a_loop() {
        let reply = format!(
            "{PARAGRAPH}\n\nSomething else, at some length, to say here.\n\n{PARAGRAPH}\n\n"
        );
        assert_eq!(loops_at(&reply, 5), None);
    }

    /// The loop can be a pair of paragraphs; the kept text ends before the
    /// first one's second copy.
    #[test]
    fn two_paragraphs_said_again_and_again_are_a_loop() {
        let other = "A second paragraph, as long as the first, saying something quite different.";
        let reply = format!("{PARAGRAPH}\n{other}\n{PARAGRAPH}\n{other}\n{PARAGRAPH}\n");
        let keep = loops_at(&reply, 9).expect("a loop");
        assert_eq!(&reply[..keep], format!("{PARAGRAPH}\n{other}\n"));
    }

    /// The same words with other spacing are the same line.
    #[test]
    fn spacing_does_not_hide_a_loop() {
        let spaced = PARAGRAPH.replace(' ', "   ");
        let reply = format!("{PARAGRAPH}\n  {spaced}  \n{PARAGRAPH}\n");
        assert!(loops_at(&reply, 3).is_some());
    }

    /// Short lines, code and tables repeat for good reasons.
    #[test]
    fn short_lines_code_and_tables_may_repeat() {
        let table_row = format!("| {PARAGRAPH} | {PARAGRAPH} |");
        let fenced = format!("```\n{PARAGRAPH}\n{PARAGRAPH}\n{PARAGRAPH}\n```\n");
        let reply = format!(
            "- one item\n- one item\n- one item\n- one item\n{table_row}\n{table_row}\n{table_row}\n{fenced}"
        );
        assert_eq!(loops_at(&reply, 4), None);
    }

    /// A line that is not ended yet is not counted: a loop shows once it has
    /// lines.
    #[test]
    fn a_line_still_streaming_is_not_counted() {
        let reply = format!("{PARAGRAPH}\n{PARAGRAPH}\n{PARAGRAPH}");
        assert_eq!(loops_at(&reply, 11), None);
    }

    /// The threshold is set against real long prose: nothing the repository
    /// itself says in markdown is a loop.
    #[test]
    fn the_repositorys_own_prose_is_never_a_loop() {
        fn markdown(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if path.is_dir() {
                    if name != "target" && !name.starts_with('.') && name != "node_modules" {
                        markdown(&path, found);
                    }
                } else if name.ends_with(".md") {
                    found.push(path);
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut files = Vec::new();
        markdown(&root, &mut files);
        assert!(
            files.len() > 10,
            "found the repository's markdown: {files:?}"
        );
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            assert_eq!(loops_at(&text, 61), None, "{}", file.display());
        }
    }
}
