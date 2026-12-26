//! What `lulu plugin add` asks before it installs, at a terminal and without
//! one, and what each answer does.

use std::path::Path;

use lulu_sdk::capabilities::plugins::install::ConsentFlags;
use serde_json::json;
use tempfile::TempDir;

use super::*;

const SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json";

/// The plugin `alpha` in a folder to install from, and a home to install into.
struct FolderSource {
    tmp: TempDir,
}

impl FolderSource {
    /// A plugin with a manifest and no parts.
    fn plain() -> Self {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("alpha");
        std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
        std::fs::write(
            dir.join("plugin.json"),
            json!({"$schema": SCHEMA, "name": "alpha", "version": "1.0.0", "description": "d"})
                .to_string(),
        )
        .unwrap();
        Self { tmp }
    }

    /// The same with a server outside the OS sandbox.
    fn outside_the_sandbox() -> Self {
        let source = Self::plain();
        let dir = source.tmp.path().join("alpha");
        std::fs::write(
            dir.join("mcp.json"),
            json!({
                "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
                "mcpServers": {"chrome": {"type": "stdio", "command": "chrome"}}
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("dev.lulu/hooks.json"),
            json!({
                "protocol": 1,
                "hooks": {},
                "outside_sandbox": [{"server": "chrome", "why": "its own sandbox"}],
            })
            .to_string(),
        )
        .unwrap();
        source
    }

    fn env(&self, interactive: bool) -> Env {
        let home = self.tmp.path().join("home");
        Env {
            config: agent::Config::default(),
            workspace: vec![self.tmp.path().join("work")],
            roots: Roots::in_storage(&agent::StorageDirs::at(&home), &[]),
            registry: String::new(),
            interactive,
            keys: None,
        }
    }

    fn installed(&self) -> bool {
        self.tmp
            .path()
            .join("home/plugins/alpha/plugin.json")
            .is_file()
    }

    /// `lulu plugin add` of the folder with `flags`, `typed` being what the
    /// person types: the status, what was printed and what was refused.
    async fn add(&self, flags: ConsentFlags, interactive: bool, typed: &str) -> Ran {
        let dir = self.tmp.path().join("alpha");
        let command = PluginCommand::Add {
            source: path(&dir),
            project: false,
            force: false,
            yes: flags.yes,
            allow_outside_sandbox: flags.outside_sandbox,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_command(
            &command,
            &self.env(interactive),
            &mut typed.as_bytes(),
            &mut out,
            &mut err,
        )
        .await;
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }
}

struct Ran {
    code: u8,
    out: String,
    err: String,
}

fn path(dir: &Path) -> String {
    dir.to_str().unwrap().to_owned()
}

const NOTHING: ConsentFlags = ConsentFlags {
    yes: false,
    outside_sandbox: false,
};
const YES: ConsentFlags = ConsentFlags {
    yes: true,
    outside_sandbox: false,
};
const BOTH: ConsentFlags = ConsentFlags {
    yes: true,
    outside_sandbox: true,
};

#[tokio::test]
async fn the_plan_is_printed_before_the_question_and_a_yes_installs() {
    let source = FolderSource::plain();
    let ran = source.add(NOTHING, true, "y\n").await;
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let plan = ran.out.find("alpha 1.0.0, a new global plugin").unwrap();
    let question = ran.out.find("Install alpha 1.0.0? [y/N] ").unwrap();
    assert!(plan < question, "{}", ran.out);
    assert!(
        ran.out.contains("Installed plugin alpha 1.0.0"),
        "{}",
        ran.out
    );
    assert!(source.installed());
}

#[tokio::test]
async fn a_no_or_an_end_of_input_installs_nothing() {
    let source = FolderSource::plain();
    for (typed, said) in [
        ("n\n", "\nNothing was installed.\n"),
        (
            "",
            "\nNo answer: nothing was installed. Pass --yes to install it without asking.\n",
        ),
    ] {
        let ran = source.add(NOTHING, true, typed).await;
        assert_eq!(ran.code, 1, "{}", ran.out);
        assert!(ran.out.ends_with(said), "{}", ran.out);
        assert!(!source.installed());
    }
}

#[tokio::test]
async fn without_a_terminal_only_the_flags_say_yes() {
    let source = FolderSource::plain();
    let ran = source.add(NOTHING, false, "y\n").await;
    assert_eq!(ran.code, 1, "{}", ran.out);
    assert!(!ran.out.contains("[y/N]"), "{}", ran.out);
    assert!(
        ran.out.ends_with(
            "Nothing was installed: stdin is not a terminal, so there is nobody to ask. Pass \
             --yes to install it without asking.\n"
        ),
        "{}",
        ran.out
    );
    assert!(!source.installed());

    let ran = source.add(YES, false, "").await;
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert!(source.installed());
}

#[tokio::test]
async fn without_a_terminal_a_server_outside_the_sandbox_needs_both_flags() {
    let source = FolderSource::outside_the_sandbox();
    let ran = source.add(NOTHING, false, "").await;
    assert_eq!(ran.code, 1, "{}", ran.out);
    assert!(
        ran.out
            .ends_with("Pass --yes and --allow-outside-sandbox to install it without asking.\n"),
        "{}",
        ran.out
    );

    let ran = source.add(YES, false, "").await;
    assert_eq!(ran.code, 1, "{}", ran.out);
    assert_eq!(
        ran.err,
        "lulu: chrome would run outside the OS sandbox, which --yes does not agree to: pass \
         --allow-outside-sandbox as well\n"
    );
    assert!(!source.installed());

    let ran = source.add(BOTH, false, "").await;
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert!(source.installed());
}

#[tokio::test]
async fn at_a_terminal_yes_alone_asks_about_the_sandbox_only() {
    let source = FolderSource::outside_the_sandbox();
    let question = "alpha's server chrome runs outside the OS sandbox. Allow it? [y/N] ";
    for typed in ["n\n", ""] {
        let ran = source.add(YES, true, typed).await;
        assert_eq!(ran.code, 1, "{}", ran.out);
        assert!(ran.out.contains(question), "{}", ran.out);
        assert!(!ran.out.contains("Install alpha"), "{}", ran.out);
        assert!(!source.installed());
    }
    let ran = source.add(YES, true, "yes\n").await;
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert!(source.installed());
}

/// The question itself names the server, so its yes needs no flag.
#[tokio::test]
async fn at_a_terminal_the_question_names_a_server_outside_the_sandbox() {
    let source = FolderSource::outside_the_sandbox();
    let ran = source.add(NOTHING, true, "y\n").await;
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert!(
        ran.out
            .contains("Install alpha 1.0.0? Its server chrome runs outside the OS sandbox. [y/N] "),
        "{}",
        ran.out
    );
    assert!(source.installed());
}
