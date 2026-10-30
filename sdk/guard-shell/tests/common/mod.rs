//! What the tables share: the directories commands run with, and a check
//! that names every row that came out wrong at once.

#![allow(dead_code, unreachable_pub)]

use guard_shell::{classify, Assessment, Paths, Rule, Shell};

/// A POSIX machine: the workspace in the home directory.
pub fn posix() -> Paths {
    Paths {
        cwd: "/home/me/work/repo".into(),
        home: "/home/me".into(),
        workspaces: vec!["/home/me/work/repo".into()],
    }
}

/// A macOS machine: home under `/Users`.
pub fn macos() -> Paths {
    Paths {
        cwd: "/Users/me/dev/repo".into(),
        home: "/Users/me".into(),
        workspaces: vec!["/Users/me/dev/repo".into()],
    }
}

/// A Windows machine.
pub fn windows() -> Paths {
    Paths {
        cwd: r"C:\Users\me\dev\repo".into(),
        home: r"C:\Users\me".into(),
        workspaces: vec![r"C:\Users\me\dev\repo".into()],
    }
}

/// The rules a line breaks, in order.
pub fn rules(command: &str, shell: Shell, paths: &Paths) -> Vec<Rule> {
    classify(command, shell, paths)
        .findings()
        .iter()
        .map(|finding| finding.rule)
        .collect()
}

/// Every `safe` line is safe and every `risky` line breaks its rule; the
/// rows that do not are named together.
pub fn check(shell: Shell, paths: &Paths, safe: &[&str], risky: &[(&str, Rule)]) {
    let mut wrong = Vec::new();
    for command in safe {
        let assessment = classify(command, shell, paths);
        if assessment != Assessment::Safe {
            wrong.push(format!(
                "expected safe: {command}\n    got {:?}",
                assessment.findings()
            ));
        }
    }
    for (command, rule) in risky {
        let found = rules(command, shell, paths);
        if !found.contains(rule) {
            wrong.push(format!(
                "expected {rule:?}: {command}\n    got {:?}",
                classify(command, shell, paths).findings()
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} rows wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
