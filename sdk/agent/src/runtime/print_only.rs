//! Whether a `bash` line only prints. A poll of a background job is a line
//! like `echo "== build =="; sleep 20; tail -n 5 build.log`: it starts with a
//! program that is no inspection, so the guards took it for a change of the
//! workspace and wiped what they remembered, the work ledger with it. It
//! changed nothing the ledger lists.
//!
//! This is the narrow answer: every part of the line is a program that only
//! prints or waits (`echo`, `sleep`, `pgrep` …) or a read of the line's own
//! kind ([`capabilities_core::ShellLineKind::Reads`]), and the line writes,
//! redirects, backgrounds or substitutes nothing. A part the check does not
//! understand (a quote that spans a `;`) makes the line a change, as it was.

use capabilities_core::{classify_shell_line, ShellLineKind, ShellScope};

/// Programs that print or wait and touch no file.
const PRINTING_PROGRAMS: [&str; 8] = [
    "echo", "printf", "sleep", "true", "pwd", "date", "pgrep", "ps",
];

/// Whether `command` only prints, waits or reads (see the module).
pub(super) fn only_prints(command: &str, scope: ShellScope<'_>) -> bool {
    // Anything that writes, backgrounds, substitutes or redirects is a change
    // until proven otherwise.
    if command.contains(['>', '<', '`'])
        || command.contains("$(")
        || command.replace("&&", "").contains('&')
    {
        return false;
    }
    let mut parts = 0;
    for part in command.split(['\n', ';', '|', '&']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        parts += 1;
        let program = part.split_whitespace().next().unwrap_or("");
        let prints = PRINTING_PROGRAMS.contains(&program);
        if !prints && classify_shell_line(part, scope) != ShellLineKind::Reads {
            return false;
        }
    }
    parts > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prints(command: &str) -> bool {
        only_prints(command, ShellScope::NONE)
    }

    /// A poll prints and reads; anything that builds, writes or runs another
    /// program is a change.
    #[test]
    fn a_poll_only_prints_and_anything_else_is_a_change() {
        assert!(prints("echo hi"));
        assert!(prints(
            "echo '== log =='; sleep 20; tail -n 5 /tmp/build.log"
        ));
        assert!(prints("echo a && pgrep -f cargo | wc -l"));
        assert!(prints("echo a\nsleep 5\ngrep -c ok build.log"));
        assert!(!prints(""));
        assert!(!prints("cargo test"));
        assert!(!prints("echo done; cargo build"));
        assert!(!prints("echo hi > out.txt"));
        assert!(!prints("echo hi >> out.txt"));
        assert!(!prints("echo $(rm x)"));
        assert!(!prints("echo `rm x`"));
        assert!(!prints("sleep 100 & rm x"));
        assert!(!prints("echo x | tee f"));
        assert!(!prints("echo x | sh"));
        assert!(!prints("echo a; rm -rf b"));
    }
}
