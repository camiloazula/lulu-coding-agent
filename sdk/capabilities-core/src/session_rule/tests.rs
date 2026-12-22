//! The session rules' tests: the shapes a rule covers, risky calls and folder rules.

use super::{for_folder, SessionRule, OUTSIDE_WRITE_REASON, READ_OUTSIDE_RULE, WRITE_OUTSIDE_RULE};
use model::RiskFinding;
use serde_json::json;
use std::path::PathBuf;

fn bash(command: &str) -> Option<SessionRule> {
    SessionRule::for_call("bash", &json!({ "command": command }))
}

/// A rule bound to an owner covers only that owner's calls of the tool.
#[test]
fn a_rule_bound_to_an_owner_covers_no_other_owners_call() {
    let call = |owner: Option<&str>| {
        SessionRule::for_call("mcp__p__search", &json!({}))
            .unwrap()
            .owned_by(owner)
    };
    let kept = call(Some("p"));
    assert!(kept.covers(&call(Some("p"))));
    assert!(!kept.covers(&call(Some("p/p"))));
    // The owner is a server and a tool: another tool of the same server
    // that comes to have the name is no one the rule was kept for.
    assert!(!call(Some("p\nsearch")).covers(&call(Some("p\nfind"))));
    assert!(call(Some("p\nsearch")).covers(&call(Some("p\nsearch"))));
    assert!(!kept.covers(&call(None)));
    assert!(!call(None).covers(&call(Some("p"))));
    assert!(call(None).covers(&call(None)));
}

fn words(command: &str) -> Option<String> {
    bash(command).map(|rule| rule.words().to_string())
}

/// A revert is asked every time: no rule covers it, so its question
/// offers no allow for the session.
#[test]
fn a_revert_has_no_session_rule() {
    let revert = json!({ "path": "a.rs", "action": "restore", "content": "" });
    assert!(SessionRule::for_call(crate::REVERT_CALL, &revert).is_none());
    assert!(SessionRule::for_call("edit", &json!({ "path": "a.rs" })).is_some());
}

/// The positive shape: a program, maybe a subcommand, then plain flags.
#[test]
fn a_command_of_the_positive_shape_is_covered_by_its_rule() {
    for (command, rule) in [
        ("cargo test", "cargo test"),
        ("cargo test --lib", "cargo test"),
        ("cargo test --workspace --all-features", "cargo test"),
        ("cargo nextest", "cargo nextest"),
        ("cargo --version", "cargo"),
        ("cargo -V", "cargo"),
        ("  git   status ", "git status"),
        ("git\tstatus", "git status"),
        ("git status --short", "git status"),
        ("git diff", "git diff"),
        ("ls -la", "ls"),
        ("ls", "ls"),
        ("make", "make"),
        ("make build", "make build"),
        ("rm -rf", "rm"),
        ("echo hi", "echo hi"),
        ("ls src", "ls src"),
        ("npm test", "npm test"),
        ("npm install", "npm install"),
        ("docker ps -a", "docker ps"),
        ("docker --version", "docker"),
        ("just verify", "just verify"),
        ("go vet", "go vet"),
        ("g++ --version", "g++"),
        ("uv sync", "uv sync"),
        ("uv --version", "uv"),
        ("git rebase", "git rebase"),
        ("git grep", "git grep"),
        ("pip install -U", "pip install"),
        ("valgrind cargo", "valgrind cargo"),
        ("ls -l -a", "ls"),
        ("ls -1", "ls"),
    ] {
        assert_eq!(words(command).as_deref(), Some(rule), "{command:?}");
    }
}

/// A rule covers a later call only when that call has the same rule.
#[test]
fn a_rule_covers_only_calls_of_the_same_shape() {
    assert_eq!(bash("cargo test --lib"), bash("cargo test"), "a flag");
    assert_eq!(bash("ls"), bash("ls -la"));
    for (allowed, other) in [
        ("cargo test", "cargo build"),
        ("cargo test", "cargo --version"),
        ("git status", "git push"),
        ("npm test", "npm install"),
        ("git rebase", "git rebase -xreboot"),
        ("git grep", "git grep -Osh -eTODO"),
        ("make", "make -fevil"),
        ("valgrind cargo", "valgrind node --test"),
        ("valgrind cargo", "valgrind m4"),
        ("valgrind cargo", "valgrind gm4"),
    ] {
        assert_ne!(bash(allowed), bash(other), "{allowed:?} vs {other:?}");
    }
    for command in ["cargo test foo", "cargo test -p lulu status"] {
        assert_eq!(bash(command), None, "a free argument: {command:?}");
    }
    // A name ending in digits is looked up as it is too: `m4` is not `m`.
    for command in ["m4", "M4 -P", "gm4 --version"] {
        assert_eq!(bash(command), None, "{command:?}");
    }
}

/// Any word outside the positive shape means no rule: Allow once only.
#[test]
fn a_command_outside_the_positive_shape_has_no_rule() {
    for section in [
        MORE_THAN_ONE_COMMAND,
        FREE_ARGUMENTS,
        VALUES_ATTACHED,
        NOT_A_BARE_NAME,
        RUNNERS,
        RUNNERS_AS_SUBCOMMANDS,
        RUNNER_SUBCOMMANDS,
        INTERPRETERS,
    ] {
        for command in section {
            assert_eq!(bash(command), None, "{command:?}");
        }
    }
    assert_eq!(
        SessionRule::for_call("bash", &json!({})),
        None,
        "no command"
    );
}

/// More than one simple command, or shell syntax in a word.
const MORE_THAN_ONE_COMMAND: &[&str] = &[
    "cargo test && rm -rf /",
    "cargo test; rm -rf /",
    "cargo test;",
    "cargo test || true",
    "cargo test | tail",
    "cargo test > out.txt",
    "cargo test&",
    "cargo test $(rm -rf /)",
    "cargo test `rm -rf /`",
    "cargo test &",
    "(cargo test)",
    "cargo test \\\n; rm -rf /",
    "cargo test\nrm -rf /",
    "cargo\ntest",
    "cargo test #x",
    "RUST_LOG=debug cargo test",
];

/// A free argument: a path, a script, a pattern, a value.
const FREE_ARGUMENTS: &[&str] = &[
    "cargo test foo",
    "cargo test -p lulu status",
    "cargo test -- --nocapture",
    "cargo test --test=foo",
    "rm -rf x",
    "ls src/a.rs",
    "ls src lib",
    "ls .",
    "ls --color=always",
    "git --no-pager diff",
    "git -c alias.x=!rm x",
    "git -C /tmp push",
    "git submodule foreach rm",
    "git bisect run rm",
    "cargo --locked install x",
    "cargo --config x test",
    "echo hi there",
    "grep -r foo",
];

/// A short option with its value attached.
const VALUES_ATTACHED: &[&str] = &[
    "git grep -Osh -eTODO",
    "git grep -eTODO",
    "git rebase -xreboot",
    "make -fevil",
    "pip install -rreqs",
    "pip install -eevil",
    "just verify -fevil",
    "man ls -Psh",
    "ls -lah",
    "-",
    "ls -",
    "ls --",
    "ls ---x",
    "ls -l-",
];

/// A program that is not a bare literal name.
const NOT_A_BARE_NAME: &[&str] = &[
    "./check.sh fast",
    "/bin/ls",
    "/bin/sh -c 'rm -rf ~'",
    "/usr/bin/env rm x",
    "\"sudo\" rm x",
    "'rm' -rf x",
    "~/bin/tool x",
    "r* -rf x",
    "{rm,ls} x",
    "python3.12 --version",
    "-x",
    "",
    "   ",
];

/// Runners.
const RUNNERS: &[&str] = &[
    "sudo cargo test",
    "env cargo test",
    "xargs rm",
    "sh -c 'rm -rf /'",
    "bash --norc",
    "dash -c x",
    "zsh -c x",
    "fish -c x",
    "find . -exec rm {} +",
    "find . -name foo",
    "find -H",
    "source x.sh",
    ". x.sh",
    "nohup cargo",
    "timeout --help",
    "nice cargo",
    "watch -n",
    "ssh host rm x",
    "parallel --version",
    "nix-shell -p x --run rm",
    "busybox sh",
    "npx prettier",
    "npx -y rm x",
    "npx sh -c x",
    "bunx --bun rm x",
    "uvx ruff",
    "uvx --from x rm",
    "arch python3 -mevil",
    "arch -x86_64",
    "gfind -delete",
    "gfind",
    "genv sh",
    "gxargs rm",
    "gnohup cargo",
    "gtimeout --help",
    "gnice cargo",
    "gstdbuf --help",
    "gtime cargo",
    "taskpolicy node --test",
    "noglob node --test",
    "coproc node --test",
    "nocorrect sh -s",
    "taskpolicy bash --login",
    "noglob cargo",
];

/// A runner or interpreter as the subcommand, whatever runs it.
const RUNNERS_AS_SUBCOMMANDS: &[&str] = &[
    "valgrind python3",
    "valgrind node --test",
    "valgrind sh -s",
    "which python3",
    "man bash",
];

/// Runner subcommands.
const RUNNER_SUBCOMMANDS: &[&str] = &[
    "uv run pytest",
    "uv run -- rm x",
    "uv tool run rm x",
    "uv run sh -c x",
    "uv run sudo rm x",
    "uv run uv run rm x",
    "uv run npx rm",
    "uv run 'rm' x",
    "uv run ./check.py",
    "poetry run env rm x",
    "uv --quiet run rm x",
    "poetry run pytest",
    "pipenv run pytest",
    "conda run -n env rm x",
    "pipx run black",
    "bundle exec rspec",
    "npm exec tsc",
    "npm x tsc",
    "npm run",
    "npm run-script",
    "pnpm dlx tsc",
    "pnpm exec",
    "yarn dlx tsc",
    "bun x tsc",
    "cargo run",
    "docker exec box ls",
    "docker run --rm img rm x",
    "docker compose exec web rm x",
    "docker compose",
    "docker -H h exec box rm x",
    "kubectl exec pod -- rm x",
    "kubectl debug",
    "nix run nixpkgs#hello",
    "nix shell nixpkgs#hello -c rm x",
    "nix develop -c rm x",
    "nix develop",
    "mise exec node@20 -- rm x",
    "mise x",
    "direnv exec . rm x",
];

/// Interpreters and evaluators.
const INTERPRETERS: &[&str] = &[
    "python3 run.py",
    "python3 /tmp/evil.py",
    "node x.js",
    "perl x.pl",
    "python3 --version",
    "python run.py",
    "Python3 -V",
    "pypy3 --version",
    "node server",
    "node --version",
    "deno run x.ts",
    "bun test",
    "perl -e",
    "ruby --version",
    "php -v",
    "lua5 -v",
    "awk --version",
    "sed s/a/b/ f",
    "sed --version",
    "jq --version",
    "osascript -e",
    "erb evil",
    "m4 mevil",
    "gm4 mevil",
    "pydoc3 pevil",
    "jshell jevil",
    "java evil",
    "jrunscript --x",
    "valgrind erb",
];

fn risk(rule: &str, target: Option<&str>) -> RiskFinding {
    RiskFinding {
        rule: rule.to_string(),
        reason: "fetches your own machine".to_string(),
        target: target.map(str::to_string),
        instead: None,
    }
}

fn asked(tool: &str, risks: &[RiskFinding]) -> Option<SessionRule> {
    SessionRule::for_asked(tool, &json!({ "url": "http://localhost:3000/" }), risks)
}

/// Nothing a gate asked about for its address has a rule, so it is asked
/// every time: a local address (a dev server on `localhost:3000`) for an
/// MCP server's tool, for `web_fetch` or any other tool, on any host;
/// another URL finding; two findings; a shell line. A call with no risks
/// keeps its own rule, and that rule never stands for a risky call.
#[test]
fn a_risky_call_has_no_rule() {
    let local = |host: &str| [risk("local_address", Some(host))];
    for tool in [
        "mcp__pages__open",
        "mcp__chrome__navigate_page",
        "web_fetch",
        "edit",
    ] {
        for host in ["localhost", "127.0.0.1", "[::1]", "app.localhost"] {
            assert_eq!(asked(tool, &local(host)), None, "{tool} {host}");
        }
    }
    for rule in [
        "metadata",
        "credentials",
        "local_file",
        "scheme",
        "unreadable",
        "delete",
    ] {
        assert_eq!(
            asked("mcp__pages__open", &[risk(rule, Some("localhost"))]),
            None,
            "{rule}"
        );
    }
    assert_eq!(
        asked(
            "mcp__pages__open",
            &[
                risk("local_address", Some("localhost")),
                risk("credentials", Some("http://…@localhost/"))
            ]
        ),
        None,
        "a local address with a password in it"
    );
    assert_eq!(
        SessionRule::for_asked("bash", &json!({"command": "git push"}), &local("localhost")),
        None,
        "a shell line"
    );
    assert_eq!(
        SessionRule::for_asked("bash", &json!({"command": "git push"}), &[]),
        bash("git push"),
        "no risks: the call's own rule"
    );
    assert!(
        asked("mcp__pages__open", &[]).is_some(),
        "a safe page keeps the tool's rule"
    );
}

#[test]
fn any_other_tool_is_covered_as_a_whole() {
    let edit = SessionRule::for_call("edit", &json!({"path": "a.rs"})).expect("a rule");
    assert_eq!(edit.words(), "edit");
    assert_eq!(
        SessionRule::for_call("edit", &json!({"path": "b.rs"})),
        Some(edit),
        "every edit"
    );
    let mcp = SessionRule::for_call("github_create_issue", &json!({})).expect("a rule");
    assert_eq!(mcp.words(), "github_create_issue");
    assert_ne!(
        SessionRule::for_call("write", &json!({})),
        SessionRule::for_call("edit", &json!({})),
        "each tool its own"
    );
}

/// Skills' trust prompt trusts one skill, so its rule is that skill.
#[test]
fn a_skill_trust_prompt_is_covered_by_its_skill() {
    let trust = |args| SessionRule::for_call("use_skill", &args);
    let review = trust(json!({"skill": "review", "content_hash": "a"})).expect("a rule");
    assert_eq!(review.words(), "review");
    assert_ne!(trust(json!({"skill": "deploy"})), Some(review));
    assert_eq!(trust(json!({})), None, "no skill");
    assert_eq!(trust(json!({"skill": ""})), None, "an empty name");
}

/// `path`, written from the root, as an absolute path of this platform.
fn absolute(path: &str) -> String {
    if cfg!(windows) {
        format!("C:{}", path.replace('/', "\\"))
    } else {
        path.to_string()
    }
}

fn beyond(rule: &str, place: &str) -> Vec<RiskFinding> {
    let reason = if rule == WRITE_OUTSIDE_RULE {
        OUTSIDE_WRITE_REASON
    } else {
        "reads beyond the workspace"
    };
    vec![RiskFinding {
        rule: rule.to_string(),
        reason: reason.to_string(),
        target: Some(place.to_string()),
        instead: None,
    }]
}

/// The rule for a file call beyond the workspace, with `/home/me` the
/// home folder.
fn folder(tool: &str, rule: &str, place: &str) -> Option<SessionRule> {
    let home = PathBuf::from(absolute("/home/me"));
    let place = if place.starts_with('/') {
        absolute(place)
    } else {
        place.to_string()
    };
    for_folder(tool, &beyond(rule, &place), Some(home))
}

/// A write beyond the workspace is covered by the file's folder, at any
/// depth below it, and an `edit` there by the same rule; a sibling
/// folder, a folder above it and a read are not.
#[test]
fn a_write_beyond_the_workspace_has_a_rule_of_its_folder() {
    let kept = folder("write", WRITE_OUTSIDE_RULE, "/data/reports/q3.md").expect("a rule");
    assert_eq!(
        kept.words(),
        format!("writes under {}", absolute("/data/reports"))
    );
    let covers = |tool: &str, rule: &str, place: &str| {
        folder(tool, rule, place).is_some_and(|call| kept.covers(&call))
    };
    assert!(covers("write", WRITE_OUTSIDE_RULE, "/data/reports/q4.md"));
    assert!(covers(
        "edit",
        WRITE_OUTSIDE_RULE,
        "/data/reports/2026/q1.md"
    ));
    assert!(!covers(
        "write",
        WRITE_OUTSIDE_RULE,
        "/data/reportsold/a.md"
    ));
    assert!(!covers("write", WRITE_OUTSIDE_RULE, "/data/a.md"));
    assert!(!covers("read", READ_OUTSIDE_RULE, "/data/reports/q3.md"));
}

/// A read beyond the workspace is covered by the file's folder, a search
/// by the folder it walks, and either covers the other below it.
#[test]
fn a_read_beyond_the_workspace_has_a_rule_of_its_folder() {
    let read = folder("read", READ_OUTSIDE_RULE, "/srv/app/logs/today.log").expect("a rule");
    assert_eq!(
        read.words(),
        format!("reads under {}", absolute("/srv/app/logs"))
    );
    let search = folder("text_search", READ_OUTSIDE_RULE, "/srv/app").expect("a rule");
    assert_eq!(
        search.words(),
        format!("reads under {}", absolute("/srv/app"))
    );
    assert!(search.covers(&read));
    assert!(!read.covers(&search), "a folder above is not covered");
    assert!(folder("write", READ_OUTSIDE_RULE, "/srv/app/x").is_none());
    assert!(folder("bash", READ_OUTSIDE_RULE, "/srv/app/x").is_none());
}

/// No rule for a folder that would allow nearly everything: the home
/// folder and what holds it, the root and a folder at the top of a disk.
/// None either for a place that is not absolute, a second finding or
/// another rule.
#[test]
fn a_broad_folder_or_another_finding_has_no_rule() {
    for place in ["/home/me/notes.md", "/home/x.md", "/x.md", "/etc/hosts"] {
        assert_eq!(folder("write", WRITE_OUTSIDE_RULE, place), None, "{place}");
    }
    assert!(folder("write", WRITE_OUTSIDE_RULE, "/home/me/notes/a.md").is_some());
    assert_eq!(folder("write", WRITE_OUTSIDE_RULE, "../notes/a.md"), None);
    assert_eq!(folder("write", "write_sensitive", "/data/x/.envrc"), None);
    // A system folder is a write beyond the workspace in its own words.
    let mut system = beyond(WRITE_OUTSIDE_RULE, &absolute("/private/etc/hosts"));
    system[0].reason = "writes to a system folder".to_string();
    assert_eq!(for_folder("write", &system, None), None);
    let mut two = beyond(WRITE_OUTSIDE_RULE, &absolute("/data/x/a.md"));
    two.extend(beyond("write_sensitive", &absolute("/data/x/a.md")));
    assert_eq!(for_folder("write", &two, None), None);
}

/// `for_asked` gives the folder rule for a lone finding beyond the
/// workspace, so the prompt offers it and the gate keeps it.
#[test]
fn for_asked_offers_the_folder_rule() {
    let place = absolute("/data/reports/q3.md");
    let risks = beyond(WRITE_OUTSIDE_RULE, &place);
    let rule = SessionRule::for_asked("write", &json!({ "path": place }), &risks).expect("a rule");
    assert_eq!(
        rule.words(),
        format!("writes under {}", absolute("/data/reports"))
    );
}

/// A rule with no folder covers only the calls whose rule is the same.
#[test]
fn a_rule_with_no_folder_covers_only_itself() {
    let test = bash("cargo test").expect("a rule");
    assert!(test.covers(&bash("cargo test --lib").expect("a rule")));
    assert!(!test.covers(&bash("cargo build").expect("a rule")));
    let write = SessionRule::for_call("write", &json!({ "path": "a.rs" })).expect("a rule");
    let outside = folder("write", WRITE_OUTSIDE_RULE, "/data/reports/q3.md").expect("a rule");
    assert!(
        !write.covers(&outside),
        "a safe write's rule never covers a risky one"
    );
    assert!(!outside.covers(&write));
}

/// Windows takes `/` for `\` and finds a folder by its name in any case: a
/// folder's rule covers a place spelled with either separator, and the home
/// folder gets no rule however its name is written. A rule covers only the
/// case it was given in: another is asked again.
#[cfg(windows)]
#[test]
fn a_windows_folder_rule_reads_either_separator_and_the_home_in_any_case() {
    let call = |place: &str| {
        for_folder(
            "write",
            &beyond(WRITE_OUTSIDE_RULE, place),
            Some(PathBuf::from(r"C:\Users\Me")),
        )
    };
    let kept = call("C:/data/reports/q3.md").expect("a rule");
    assert_eq!(kept.words(), r"writes under C:\data\reports");
    assert!(kept.covers(&call(r"C:\data\reports\2026\q1.md").expect("a rule")));
    assert!(kept.covers(&call("c:/data/reports/q4.md").expect("a rule")));
    assert!(!kept.covers(&call(r"C:\Data\Reports\q4.md").expect("a rule")));
    for home in [r"C:\Users\Me\a.md", "c:/users/me/a.md", r"C:\USERS\me\a.md"] {
        assert_eq!(call(home), None, "{home}");
    }
}
