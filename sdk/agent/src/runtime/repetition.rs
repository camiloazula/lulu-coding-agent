//! Spotting a reply that has started to repeat itself while it streams (#207).
//!
//! A weak local model sometimes says one paragraph again and again, word for
//! word, until the length limit ends it (the 2026-10-04 session). The rule is
//! on lines, the unit such a loop is made of: a line of prose that the reply
//! has said twice, and says a third time with the same lines between its
//! copies each time, is a block repeating back to back, a loop. A line said
//! again elsewhere in a reply (a log line in unfenced output, a shared bullet)
//! is not one.
//!
//! The values are conservative choices, not fitted to data: a line must be at
//! least [`MIN_LINE_CHARS`] long to count (a heading, a bullet or a label may
//! repeat) and a block must come round three times (the first copy is the model
//! saying it, the second may be it quoting itself, the third is a loop). The
//! repository's own markdown and the replies kept in a developer's session
//! store were run through the rule and none trips it; the markdown is kept as a
//! guard (see the corpus test) so that a change to the rule that makes it
//! cut real prose fails. A loop that never ends a line is not caught; the
//! length limit still ends it.

use std::collections::HashMap;

/// A line with fewer non-space characters than this may repeat freely: a
/// heading, a bullet, a table cell, a `}`.
const MIN_LINE_CHARS: usize = 60;

/// A finished line: its words, spaced singly, and where it began in the reply.
struct Line {
    words: String,
    at: usize,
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
    /// A tool call written as text has opened (`<function=…>`, `<tool_call>`):
    /// its body is the call's argument, a file's lines say what they say, and
    /// the call is the point of the reply, as a native one is. The watch is
    /// off for the rest of the stream.
    in_call: bool,
    /// Every finished line of the reply.
    lines: Vec<Line>,
    /// For each line of prose long enough to count, where it has been said
    /// (indices into `lines`).
    said: HashMap<String, Vec<usize>>,
}

/// Whether `line` opens a tool call written as text. An opener inside inline
/// code (an odd number of backticks before it) is a mention, not a call; so is
/// one inside a fenced block, which the caller rules out.
fn opens_call(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    ["<function=", "<tool_call"].iter().any(|opener| {
        lower
            .match_indices(opener)
            .any(|(at, _)| lower[..at].matches('`').count().is_multiple_of(2))
    })
}

impl RepeatWatch {
    /// Take the next piece of the reply. `Some(keep)` once the reply is a
    /// loop: the first `keep` bytes of it are the reply without the loop (they
    /// end where the block's second copy began).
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
        let words = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !self.in_call && !self.in_fence {
            self.in_call = opens_call(line);
        }
        if self.in_call {
            return None;
        }
        let at_fence = line.starts_with("```") || line.starts_with("~~~");
        let counts = !at_fence
            && !self.in_fence
            && !line.starts_with('|')
            && words.chars().filter(|ch| !ch.is_whitespace()).count() >= MIN_LINE_CHARS;
        if at_fence {
            self.in_fence = !self.in_fence;
        }
        let index = self.lines.len();
        self.lines.push(Line {
            words: words.clone(),
            at,
        });
        if !counts {
            return None;
        }
        let places = self.said.entry(words).or_default();
        places.push(index);
        // The third copy of the line, the last three places it was said.
        let [.., first, second, third] = places.as_slice() else {
            return None;
        };
        let (first, second, third) = (*first, *second, *third);
        self.loop_start(first, second, third)
    }

    /// Where the loop began, when the line said at `first`, `second` and
    /// `third` is a block coming round: the lines between its first and second
    /// copies are the lines between its second and third. The cut is at the
    /// block's second copy, taken back over the non-blank lines just before it
    /// that the first copy also has (a heading), so no heading is left over.
    fn loop_start(&self, first: usize, second: usize, third: usize) -> Option<usize> {
        let words = |range: std::ops::Range<usize>| self.lines[range].iter().map(|l| &l.words);
        if second - first != third - second || !words(first..second).eq(words(second..third)) {
            return None;
        }
        let block = second - first;
        let mut back = 0;
        while back + 1 < block
            && first > back
            && !self.lines[second - 1 - back].words.is_empty()
            && self.lines[first - 1 - back].words == self.lines[second - 1 - back].words
        {
            back += 1;
        }
        Some(self.lines[second - back].at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARAGRAPH: &str = "The configuration file is read once at startup and never reloaded, so a change needs a restart.";
    const OTHER: &str =
        "A second paragraph, as long as the first, saying something quite different.";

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

    /// A paragraph said a third time, back to back, is a loop, and what is
    /// kept is the reply up to the second copy.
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
        let reply = format!("{PARAGRAPH}\n\n{OTHER}\n\n{PARAGRAPH}\n\n");
        assert_eq!(loops_at(&reply, 5), None);
    }

    /// A line said three times in a reply is not a loop when the copies are
    /// not a block coming round: the same line in unfenced test output, a
    /// bullet shared by three entries. What stands between the copies is
    /// different each time, and none of it may be dropped.
    #[test]
    fn a_line_said_three_times_among_other_things_is_not_a_loop() {
        let reply = format!(
            "{PARAGRAPH}\n\nFirst, {OTHER}\n\n{PARAGRAPH}\n\nThen, a third thing, said at some length here.\n\n{PARAGRAPH}\n\nThat is all.\n\n"
        );
        assert_eq!(loops_at(&reply, 9), None);
    }

    /// The loop can be a pair of paragraphs; the kept text ends before the
    /// first one's second copy.
    #[test]
    fn two_paragraphs_said_again_and_again_are_a_loop() {
        let reply = format!("{PARAGRAPH}\n{OTHER}\n{PARAGRAPH}\n{OTHER}\n{PARAGRAPH}\n");
        let keep = loops_at(&reply, 9).expect("a loop");
        assert_eq!(&reply[..keep], format!("{PARAGRAPH}\n{OTHER}\n"));
    }

    /// A block that opens with a short line (a heading) is cut back to its
    /// heading, so the saved reply does not end on a heading with nothing
    /// under it.
    #[test]
    fn the_cut_takes_back_the_heading_the_block_opens_with() {
        let block = format!("## Summary\n{PARAGRAPH}\n");
        let reply = format!("Intro.\n\n{block}{block}{block}");
        let keep = loops_at(&reply, 13).expect("a loop");
        assert_eq!(&reply[..keep], format!("Intro.\n\n{block}"));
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

    /// A tool call written as text carries a file's lines, which may repeat: the
    /// watch stands down for the rest of the stream once one opens.
    #[test]
    fn a_tool_call_written_as_text_is_not_watched() {
        let body = format!("{PARAGRAPH}\n").repeat(4);
        let reply = format!(
            "Writing it.\n<function=write_file>\n<parameter=content>\n{body}</parameter>\n</function>\n"
        );
        assert_eq!(loops_at(&reply, 7), None);
        let call = reply.replace("<function=write_file>", "<tool_call>");
        assert_eq!(loops_at(&call, 7), None);
    }

    /// Mentioning a call's opener (in inline code, or in a fenced example) is
    /// not opening one: the watch stays on, and a loop after it is cut.
    #[test]
    fn a_mention_of_a_tool_call_opener_does_not_stand_the_watch_down() {
        let mention = "Models sometimes write `<function=write_file>` or `<tool_call>` as text.\n";
        let fenced = "```\n<function=write_file>\n```\n";
        let looping = format!("{PARAGRAPH}\n").repeat(4);
        for before in [mention.to_string(), fenced.to_string()] {
            let reply = format!("{before}{looping}");
            assert!(loops_at(&reply, 7).is_some(), "{before:?}");
        }
    }

    /// A line that is not ended yet is not counted: a loop shows once it has
    /// lines.
    #[test]
    fn a_line_still_streaming_is_not_counted() {
        let reply = format!("{PARAGRAPH}\n{PARAGRAPH}\n{PARAGRAPH}");
        assert_eq!(loops_at(&reply, 11), None);
    }

    /// A guard, not a fit: nothing the repository itself says in markdown (its
    /// docs and the files at its top) is a loop, so a change to the rule that
    /// cuts real prose fails here. The files are walked from `docs/` and the
    /// top, not the whole tree, so a fixture kept elsewhere can hold a
    /// repeating reply on purpose.
    #[test]
    fn the_repositorys_own_prose_is_never_a_loop() {
        fn markdown(dir: &std::path::Path, deep: bool, found: &mut Vec<std::path::PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if deep {
                        markdown(&path, true, found);
                    }
                } else if path.extension().is_some_and(|ext| ext == "md") {
                    found.push(path);
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut files = Vec::new();
        markdown(&root, false, &mut files);
        markdown(&root.join("docs"), true, &mut files);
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
