//! What a running tool reports leaves the run only after the passes its result
//! gets: the mandatory redaction, and the removal of the characters a terminal
//! would obey. The result's own passes run later (`finalize_tool_result`), so
//! a line shown while the call runs would otherwise carry a secret the result
//! never does.

use capabilities_core::sanitize_text;

/// More held back than this is not worth holding: a block that never closes.
const HELD_LIMIT: usize = 64 * 1024;

/// Lines in, scrubbed lines out. A rule that spans lines (a private key block)
/// needs the block whole, so its lines are held until the block closes, and
/// never released if it does not: the call's result is the record.
#[derive(Default)]
pub(super) struct ProgressScrub {
    held: String,
}

impl ProgressScrub {
    /// Take `chunk`, whole lines, and give back what is safe to show.
    pub(super) fn push(&mut self, chunk: &str) -> String {
        self.held.push_str(chunk);
        let hold_from = open_block(&self.held);
        let ready = self.held[..hold_from].to_string();
        self.held.drain(..hold_from);
        if self.held.len() > HELD_LIMIT {
            self.held.clear();
        }
        let mut text = sanitize_text(&ready).into_owned();
        redaction::scrub_text(&mut text);
        text
    }
}

/// Where a block that has begun and not ended starts (its line), or the
/// text's length when none is open.
fn open_block(text: &str) -> usize {
    const BEGIN: &str = "-----BEGIN ";
    const END: &str = "-----END ";
    let mut open = None;
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let (next_begin, next_end) = (rest.find(BEGIN), rest.find(END));
        match (next_begin, next_end) {
            (Some(begin), Some(end)) if end < begin => {
                open = None;
                at += end + END.len();
            }
            (Some(begin), _) => {
                if open.is_none() {
                    open = Some(text[..at + begin].rfind('\n').map_or(0, |line| line + 1));
                }
                at += begin + BEGIN.len();
            }
            (None, Some(end)) => {
                open = None;
                at += end + END.len();
            }
            (None, None) => break,
        }
    }
    open.unwrap_or(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_key() -> String {
        [
            "sk-ant-api03-",
            "aB3dEf6GhIjKlM9nOpQrStUvWxYz",
            "12cD3456eF7gH8",
        ]
        .concat()
    }

    #[test]
    fn a_secret_in_a_line_is_scrubbed_and_controls_are_removed() {
        let mut scrub = ProgressScrub::default();
        let shown = scrub.push(&format!("key {}\n\x1b[31mred\x1b[0m\r\n", fake_key()));
        assert!(!shown.contains("sk-ant-"), "{shown}");
        assert!(shown.contains("[redacted:api_key]"), "{shown}");
        assert!(
            !shown.contains('\x1b') && !shown.contains('\r'),
            "{shown:?}"
        );
    }

    #[test]
    fn a_private_key_block_is_held_until_it_is_whole() {
        let mut scrub = ProgressScrub::default();
        assert_eq!(scrub.push("before\n"), "before\n");
        assert_eq!(
            scrub.push(
                "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW\n"
            ),
            "",
            "nothing of an open block is shown"
        );
        let shown = scrub.push(
            "QyNTUxOQAAACAK7mQ2Lr0Xb1uVg3Zt9xJp4YhR8dNfCw5SeAqTz6WvLoU\n-----END OPENSSH PRIVATE KEY-----\nafter\n",
        );
        assert!(
            !shown.contains("b3BlbnNzaC1r") && !shown.contains("QyNTUxOQAAACAK"),
            "{shown}"
        );
        assert!(shown.ends_with("after\n"), "{shown}");
        // As `cat -n` numbers it, a line at a time: held, then masked whole.
        let mut scrub = ProgressScrub::default();
        let body = "Zm9yZ2VkS2V5".repeat(6);
        assert_eq!(scrub.push("     1\t-----BEGIN RSA PRIVATE KEY-----\n"), "");
        assert_eq!(scrub.push(&format!("     2\t{body}\n")), "");
        let shown = scrub.push("     3\t-----END RSA PRIVATE KEY-----\n");
        assert_eq!(shown, "     1\t[redacted:private_key]\n");
        // A block that never closes is never shown.
        let mut scrub = ProgressScrub::default();
        scrub.push("-----BEGIN RSA PRIVATE KEY-----\nsecretbytes\n");
        assert_eq!(scrub.push("more\n"), "");
    }
}
