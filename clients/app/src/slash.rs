//! A line typed into the composer that starts with a slash is a command, not
//! a message (`docs/design/app.md` §10): it is read here and run through one
//! dispatcher, the builtins by the window and every other verb by the agent
//! (`AgentOp::Slash`), never sent to the model as chat.

/// A command line: the verb without its slash, and the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandLine {
    pub verb: String,
    pub arg: String,
}

/// `text` as a command line, or `None` when it is a message: it must start
/// with `/` and a verb (letters, digits, `-` and `_`), so a path such as
/// `/usr/bin is where` stays a message.
#[must_use]
pub fn parse(text: &str) -> Option<CommandLine> {
    let (word, arg) = agent::commands::command_parts(text);
    let verb = word.strip_prefix('/')?;
    let plain = !verb.is_empty()
        && verb
            .chars()
            .all(|ch| ch.is_alphanumeric() || ch == '-' || ch == '_');
    plain.then(|| CommandLine {
        verb: verb.to_lowercase(),
        arg: arg.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_leading_slash_and_a_verb_make_a_command() {
        assert_eq!(
            parse("/model openai:qwen  "),
            Some(CommandLine {
                verb: "model".to_string(),
                arg: "openai:qwen".to_string()
            })
        );
        assert_eq!(
            parse("  /Mode").map(|line| line.verb),
            Some("mode".to_string())
        );
        assert_eq!(parse("/release-model now").unwrap().arg, "now");
    }

    #[test]
    fn a_path_or_a_message_is_not_one() {
        for text in [
            "/usr/bin is where it lives",
            "/",
            "hello /model",
            "",
            "// x",
        ] {
            assert_eq!(parse(text), None, "{text:?}");
        }
    }
}
