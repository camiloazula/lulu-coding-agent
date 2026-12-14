//! What a shell line may have shown: nothing, the files it printed, searched, or any file.

use super::*;

fn at(paths: &[&str]) -> Looked {
    Looked::At(paths.iter().map(|path| (*path).to_string()).collect())
}

#[test]
fn a_line_that_prints_no_file_shows_nothing() {
    for command in [
        "git status && git log --oneline -20",
        "git status -sb && git log --stat --graph -5",
        "git commit -am 'fix: the parser' && git push",
        "git add src/a.rs && git reflog -10",
        "git add -A && git commit -m 'x'",
        "ls -la src && mkdir -p out && cp a.rs out/ && mv b c && rm -f d",
        "cargo fmt --all",
        "wc -l src/*.rs",
        "echo '=== SHELL ===' && pwd && which cargo",
        "find . -name '*.rs' -not -path './target/*' | sort > /tmp/all.txt",
        "cd /ws/capabilities",
        "sed -i 's/a/b/' src/a.rs",
    ] {
        assert_eq!(shell_looked(command), at(&[]), "{command}");
    }
}

#[test]
fn a_line_that_prints_files_shows_those() {
    assert_eq!(shell_looked("cat src/a.rs"), at(&["src/a.rs"]));
    assert_eq!(
        shell_looked("sed -n '10,40p' src/a.rs | nl"),
        at(&["10,40p", "src/a.rs"])
    );
    assert_eq!(
        shell_looked("head -n 30 a.rs && tail -5 b.rs"),
        at(&["30", "a.rs", "b.rs"])
    );
    assert_eq!(shell_looked("cat src/*.rs"), at(&["src"]));
    // A filter of its input shows what came before it.
    assert_eq!(shell_looked("cat a.rs | sort | head -3"), at(&["a.rs"]));
    // A heredoc is the model's own text.
    assert_eq!(shell_looked("cat > notes.md << 'EOF'\nhi\nEOF"), at(&[]));
    assert_eq!(shell_looked("grep -c x <<< 'a x'"), at(&[]));
    // A file fed to a program's input, whatever the program.
    for (command, files) in [
        ("cat < src/a.rs", &["src/a.rs"][..]),
        ("head -80 < src/a.rs", &["src/a.rs"]),
        ("sort < a.rs", &["a.rs"]),
        ("jq . < cfg.json", &["cfg.json", "."]),
        ("grep -n x < a.rs", &["a.rs"]),
        ("wc -l < a.rs", &["a.rs"]),
    ] {
        assert_eq!(shell_looked(command), at(files), "{command}");
    }
    assert_eq!(shell_looked("cat < /dev/null"), at(&[]));
}

#[test]
fn a_search_shows_the_files_under_what_it_searched() {
    assert_eq!(
        shell_looked("grep -rn 'Command::new' capabilities/ sdk/ | head -40"),
        at(&["capabilities/", "sdk/"])
    );
    assert_eq!(shell_looked("rg -n unsafe"), at(&["."]));
    assert_eq!(shell_looked("grep -rn unsafe"), at(&["."]));
    assert_eq!(shell_looked("git grep -n unsafe -- src"), at(&["src"]));
    assert_eq!(
        shell_looked("grep -n -A3 'fn main' src/main.rs"),
        at(&["src/main.rs"])
    );
    assert_eq!(shell_looked("grep -n x a.rs | grep -v test"), at(&["a.rs"]));
    assert_eq!(shell_looked("grep -rn x src/**/*.rs"), at(&["src"]));
}

#[test]
fn a_line_that_may_print_any_file_is_anywhere() {
    for command in [
        "cargo build",
        "cargo test --workspace",
        "cargo fmt --check",
        "git diff",
        "git show HEAD",
        "git log -p src/a.rs",
        "git -C other status",
        "git log -p -3",
        "git log -U5 src/a.rs",
        "git log --unified=0",
        "git log --cc",
        "git log -c",
        "git log --word-diff",
        "git log --patch-with-stat",
        "git log -L 10,20:src/a.rs",
        "git log --oneline -1p",
        "git reflog -p",
        "git status -v",
        "git status --verbose",
        "git add -p src/a.rs",
        "git checkout --patch",
        "git commit -pm 'x'",
        "git reset -p",
        "git restore -p .",
        "diff <(sort a) <(sort b)",
        "python3 scripts/check.py",
        "cat $FILE",
        "cat ~/notes.md",
        "find . -name '*.rs' -exec cat {} +",
        "for f in *.rs; do cat \"$f\"; done",
        "grep -n x $(git ls-files)",
        "echo \"$(cat a.rs)\"",
        "echo `cat a.rs`",
        "(cd sub && cargo test)",
        "make",
    ] {
        assert_eq!(shell_looked(command), Looked::Anywhere, "{command}");
    }
}
