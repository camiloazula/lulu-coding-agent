//! Which tool results carry file text the model may copy into an edit, and so are never
//! cleaned.

use capabilities_core::{first_shell_command, runs_inspection_program, ToolIdentity};
use serde_json::Value;

/// Whether the result of this call carries file text the model may copy into
/// an edit, which must reach it exactly as the file holds it.
pub(crate) fn carries_file_text(name: &str, args: &Value) -> bool {
    match ToolIdentity::parse(name) {
        Some(
            ToolIdentity::Read
            | ToolIdentity::Write
            | ToolIdentity::Edit
            | ToolIdentity::TextSearch
            | ToolIdentity::AstSearch,
        ) => true,
        Some(ToolIdentity::Bash) => args
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(prints_file_text),
        _ => false,
    }
}

/// Commands besides [`SHELL_INSPECTION_COMMANDS`] that print file text: a
/// weak model often reads a range with `sed -n 10,60p f`. Kept here, not in
/// that list, which also drives the gathering streak.
///
/// [`SHELL_INSPECTION_COMMANDS`]: capabilities_core::SHELL_INSPECTION_COMMANDS
const FILE_PRINTING_COMMANDS: &[&str] =
    &["sed", "awk", "nl", "diff", "cmp", "xxd", "od", "hexdump"];

/// `git` subcommands that print file text or patches.
const FILE_PRINTING_GIT: &[&str] = &["show", "diff", "blame", "cat-file"];

/// Whether a `bash` command's first command (after a leading `cd dir &&`)
/// prints file text: an inspection command such as `cat`, one of
/// [`FILE_PRINTING_COMMANDS`], or `git show`/`diff`/`blame`/`cat-file`/`log -p`.
fn prints_file_text(command: &str) -> bool {
    // The program alone, not "only reads": `cat f | tee g` writes a file and
    // still prints the text to the model, which must reach it exactly.
    if runs_inspection_program(command) {
        return true;
    }
    let words = first_shell_command(command);
    match words.split_first() {
        Some((&"git", rest)) => git_prints_file_text(rest),
        Some((program, _)) => FILE_PRINTING_COMMANDS.contains(program),
        None => false,
    }
}

/// Whether `git <rest>` prints file text. Global options before the
/// subcommand are skipped, with the value of `-C` and `-c`.
fn git_prints_file_text(rest: &[&str]) -> bool {
    let mut words = rest.iter();
    let subcommand = loop {
        match words.next() {
            Some(&("-C" | "-c")) => {
                words.next();
            }
            Some(word) if word.starts_with('-') => {}
            Some(word) => break *word,
            None => return false,
        }
    };
    FILE_PRINTING_GIT.contains(&subcommand)
        || (subcommand == "log" && words.any(|word| matches!(*word, "-p" | "-u" | "--patch")))
}
