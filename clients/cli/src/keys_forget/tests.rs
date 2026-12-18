use std::io::Cursor;

use agent::credentials::{service_for_home, MemoryStore};

use super::*;

const CANARY: &str = "sk-CANARY-do-not-print-0123456789";

fn name(text: &str) -> ProviderName {
    ProviderName::new(text).expect("a valid provider name")
}

fn secret() -> SecretString {
    SecretString::from(CANARY.to_string())
}

/// A store holding a key for each of `providers`.
fn store_with(providers: &[&str]) -> MemoryStore {
    let store = MemoryStore::new();
    for provider in providers {
        store
            .set(&provider_account(provider), &secret())
            .expect("a memory store takes a key");
    }
    store
}

struct Run {
    code: u8,
    output: String,
}

fn run_with(
    store: &dyn CredentialStore,
    marked: &[&str],
    named: &[&str],
    yes: bool,
    answer: &str,
) -> Run {
    run_on(store, marked, named, yes, Stdin::Terminal(answer))
}

/// What stdin holds, and whether it is a terminal.
enum Stdin<'a> {
    /// A terminal, with this answer typed.
    Terminal(&'a str),
    /// Not a terminal (a pipe, a script), with this on it.
    Piped(&'a str),
}

/// [`run_with`] where stdin is, or is not, a terminal.
fn run_on(
    store: &dyn CredentialStore,
    marked: &[&str],
    named: &[&str],
    yes: bool,
    stdin: Stdin<'_>,
) -> Run {
    let (answer, interactive) = match stdin {
        Stdin::Terminal(answer) => (answer, true),
        Stdin::Piped(answer) => (answer, false),
    };
    let marked: Vec<ProviderName> = marked.iter().map(|text| name(text)).collect();
    let named: Vec<ProviderName> = named.iter().map(|text| name(text)).collect();
    let inputs = Inputs {
        service: "lulu-coding-agent:/some/home",
        store,
        marked: &marked,
        named: &named,
        named_accounts: &[],
        yes,
        interactive,
    };
    let mut out = Vec::new();
    let code = forget(&inputs, &mut Cursor::new(answer.to_string()), &mut out);
    let output = String::from_utf8(out).expect("utf-8 output");
    assert!(!output.contains(CANARY), "a key was printed:\n{output}");
    Run { code, output }
}

fn accounts(store: &MemoryStore) -> Vec<String> {
    store
        .accounts()
        .expect("a memory store lists")
        .expect("and says so")
}

/// A store that cannot list (a platform without search), keeping entries in
/// memory; `fail` makes the delete of one account fail.
struct Unlisted {
    inner: MemoryStore,
    fail: Option<String>,
}

impl CredentialStore for Unlisted {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        self.inner.get(account)
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        self.inner.set(account, secret)
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        if self.fail.as_deref() == Some(account) {
            return Err(CredentialError::Denied("the user said no".to_string()));
        }
        self.inner.delete(account)
    }

    fn is_available(&self) -> bool {
        true
    }
}

fn unlisted(providers: &[&str], fail: Option<&str>) -> Unlisted {
    Unlisted {
        inner: store_with(providers),
        fail: fail.map(provider_account),
    }
}

// --- Which service -------------------------------------------------------

fn request(service: Option<&str>, home: Option<&str>) -> Forget {
    Forget {
        service: service.map(str::to_string),
        home: home.map(PathBuf::from),
        ..Forget::default()
    }
}

fn resolved(request: &Forget, env: Option<&str>) -> Result<Target, String> {
    resolve(
        request,
        env.map(OsString::from),
        Path::new("/work"),
        Path::new("/default/.lulu"),
    )
    .map_err(|error| error.to_string())
}

/// A service that is not one of lulu's is refused, whatever it looks like: the
/// command deletes keyring entries.
#[test]
fn a_service_that_is_not_lulus_is_refused() {
    for foreign in [
        "com.apple.account",
        "lulu-coding-agent", // the bare name no home uses
        "lulu-coding-agent:",
        "lulu-coding-agentx:/home",
        "Lulu-Coding-Agent:/home",
        "other:lulu-coding-agent:/home",
        "",
    ] {
        let error = resolved(&request(Some(foreign), None), None).unwrap_err();
        assert!(error.contains("refusing the service"), "{foreign}: {error}");
    }
    let ok = resolved(
        &request(Some("lulu-coding-agent:/gone/sandbox"), None),
        None,
    )
    .unwrap();
    assert_eq!(
        ok,
        Target {
            service: "lulu-coding-agent:/gone/sandbox".to_string(),
            home: None
        }
    );
}

#[test]
fn a_service_and_a_home_are_not_combined_and_the_environment_does_not_matter() {
    let error = resolved(&request(Some("lulu-coding-agent:/x"), Some("/y")), None).unwrap_err();
    assert!(error.contains("--service"), "{error}");
    // `LULU_HOME` is the home in force, not a second answer: the service wins.
    let target = resolved(&request(Some("lulu-coding-agent:/x"), None), Some("/env")).unwrap();
    assert_eq!(target.service, "lulu-coding-agent:/x");
}

/// With no `--service` the service is the home's, worked out from the path:
/// `--home`, else `LULU_HOME`, else the default home; and nothing is created.
#[test]
fn the_service_is_the_homes_and_no_home_is_created() {
    let scratch = tempfile::tempdir().expect("a temp dir");
    let flagged = scratch.path().join("sandbox/never-created");
    let env_home = scratch.path().join("in-force");
    let flag = flagged.to_string_lossy().into_owned();
    let env = env_home.to_string_lossy().into_owned();

    let target = resolved(&request(None, Some(&flag)), Some(&env)).unwrap();
    assert_eq!(target.service, service_for_home(&flagged));
    assert_eq!(target.home.as_deref(), Some(flagged.as_path()));
    let from_env = resolved(&request(None, None), Some(&env)).unwrap();
    assert_eq!(from_env.service, service_for_home(&env_home));
    let default = resolved(&request(None, None), None).unwrap();
    assert_eq!(
        default.service,
        service_for_home(Path::new("/default/.lulu"))
    );
    // A relative `--home` starts at the working directory.
    let relative = resolved(&request(None, Some("box/../sandbox")), None).unwrap();
    assert_eq!(relative.home.as_deref(), Some(Path::new("/work/sandbox")));
    assert!(resolved(&request(None, Some("")), None).is_err());

    assert!(
        !flagged.exists() && !env_home.exists(),
        "nothing is created"
    );
    assert_eq!(
        std::fs::read_dir(scratch.path()).unwrap().count(),
        0,
        "nothing is created"
    );
}

// --- Which providers -------------------------------------------------------

#[test]
fn the_config_marks_are_read_without_the_home_in_force() {
    let home = tempfile::tempdir().expect("a home");
    assert_eq!(marked_providers(home.path()), (Vec::new(), None));
    std::fs::write(
        home.path().join("config.yaml"),
        "providers:\n  anthropic: {has_keyring_secret: true}\n  Local Ollama: {base_url: 'http://127.0.0.1:1', protocol: openai-compatible}\n  Groq: {has_keyring_secret: true, base_url: 'http://127.0.0.1:2', protocol: openai-compatible}\n",
    )
    .expect("write the config");
    let (marked, note) = marked_providers(home.path());
    assert_eq!(note, None);
    assert_eq!(marked, [name("Groq"), name("anthropic")]);

    std::fs::write(home.path().join("config.yaml"), "providers: [oops").expect("write");
    let (marked, note) = marked_providers(home.path());
    assert!(marked.is_empty());
    let note = note.expect("a note says the file is unreadable");
    assert!(
        note.contains("Could not read") && note.contains("config.yaml"),
        "{note}"
    );
}

/// Entries the listing shows are removed, the config's marks are included, a
/// key is never printed, and the other entries stay.
#[test]
fn it_removes_what_the_config_marks_and_the_keyring_lists() {
    let store = store_with(&["anthropic", "Work OpenAI", "Local Ollama"]);
    store
        .set("something-else", &secret())
        .expect("another entry");
    let run = run_with(&store, &["anthropic", "Groq"], &[], true, "");
    assert_eq!(run.code, 0, "{}", run.output);
    assert_eq!(accounts(&store), ["something-else"], "{}", run.output);
    for line in [
        "Keyring service: lulu-coding-agent:/some/home",
        "removed provider:Local Ollama",
        "removed provider:Work OpenAI",
        "removed provider:anthropic",
        "Groq: no entry in the keyring",
        "1 other entry under this service (it is) not named like a provider: left alone.",
        "Done: 3 removed, 0 failed.",
    ] {
        assert!(run.output.contains(line), "{line}\n{}", run.output);
    }
}

/// Named providers are the whole set: another provider's entry stays.
#[test]
fn named_providers_are_removed_and_only_those() {
    let store = store_with(&["anthropic", "openai", "Groq"]);
    let run = run_with(&store, &["anthropic"], &["Groq", "never-had-one"], true, "");
    assert_eq!(run.code, 0, "{}", run.output);
    assert_eq!(
        accounts(&store),
        ["provider:anthropic", "provider:openai"],
        "{}",
        run.output
    );
    assert!(
        run.output.contains("removed provider:Groq"),
        "{}",
        run.output
    );
    assert!(
        run.output
            .contains("never-had-one: no entry in the keyring"),
        "{}",
        run.output
    );
}

// --- Asking -------------------------------------------------------------------

/// Without `--yes` it lists, asks, and removes only on a yes.
#[test]
fn it_asks_before_it_deletes() {
    for answer in ["y\n", "Y\n", "yes\n", " YES \r\n"] {
        let store = store_with(&["anthropic"]);
        let run = run_with(&store, &[], &[], false, answer);
        assert_eq!(run.code, 0, "{answer:?}\n{}", run.output);
        assert!(accounts(&store).is_empty(), "{answer:?}");
        assert!(run.output.contains("These entries will be removed:"));
        assert!(run.output.contains("Remove them? [y/N] "));
        assert!(run.output.contains("  provider:anthropic"));
    }
    for answer in ["n\n", "\n", "no\n", "yep\n", "sure\n"] {
        let store = store_with(&["anthropic"]);
        let run = run_with(&store, &[], &[], false, answer);
        assert_eq!(run.code, 1, "{answer:?}\n{}", run.output);
        assert_eq!(accounts(&store), ["provider:anthropic"], "{answer:?}");
        assert!(
            run.output.contains("Nothing was removed."),
            "{}",
            run.output
        );
    }
}

/// No answer at all (a closed stdin, as in a script or a pipe from nothing) is
/// a refusal that says how to go ahead, never a yes.
#[test]
fn no_answer_without_yes_removes_nothing() {
    let store = store_with(&["anthropic"]);
    let run = run_with(&store, &[], &[], false, "");
    assert_eq!(run.code, 1, "{}", run.output);
    assert_eq!(accounts(&store), ["provider:anthropic"]);
    assert!(
        run.output.contains("No answer") && run.output.contains("--yes"),
        "{}",
        run.output
    );
}

/// `--yes` does not read stdin at all.
#[test]
fn yes_does_not_ask() {
    let store = store_with(&["anthropic"]);
    let run = run_with(&store, &[], &[], true, "n\n");
    assert_eq!(run.code, 0, "{}", run.output);
    assert!(accounts(&store).is_empty());
    assert!(!run.output.contains("[y/N]"), "{}", run.output);
}

// --- What cannot be done -------------------------------------------------------

/// A platform that cannot list works from the marks and the names, asks to
/// remove them and says it cannot tell whether they existed; a refusal on one
/// entry is reported and fails the run without stopping the others.
#[test]
fn a_keyring_that_cannot_list_works_from_the_names_and_reports_failures() {
    let store = unlisted(&["anthropic", "Groq"], Some("Groq"));
    let run = run_with(&store, &["anthropic"], &["anthropic", "Groq"], true, "");
    assert_eq!(run.code, 1, "{}", run.output);
    for line in [
        "provider:anthropic (this keyring does not say whether it exists)",
        "asked the keyring to forget provider:anthropic",
        "could not remove provider:Groq: the user said no",
        "Done: 1 asked (not known to exist), 1 failed.",
    ] {
        assert!(run.output.contains(line), "{line}\n{}", run.output);
    }
    assert!(
        store.get("provider:Groq").unwrap().is_some(),
        "the refused entry is still there"
    );
    assert!(store.get("provider:anthropic").unwrap().is_none());
}

/// With no listing, no marks and no names there is nothing it can find: it
/// says so and exits 1 rather than reporting a clean sweep.
#[test]
fn nothing_to_go_on_is_not_a_clean_sweep() {
    let store = unlisted(&["anthropic"], None);
    let run = run_with(&store, &[], &[], true, "");
    assert_eq!(run.code, 1, "{}", run.output);
    assert!(run.output.contains("name the providers"), "{}", run.output);
    assert!(store.get("provider:anthropic").unwrap().is_some());

    // The same with a listing is simply nothing to forget.
    let run = run_with(&MemoryStore::new(), &[], &[], true, "");
    assert_eq!(run.code, 0, "{}", run.output);
    assert!(run.output.contains("Nothing to forget."), "{}", run.output);
}

#[test]
fn no_keyring_at_all_removes_nothing_and_says_so() {
    let run = run_with(&MemoryStore::unavailable(), &["anthropic"], &[], true, "");
    assert_eq!(run.code, 1, "{}", run.output);
    assert!(
        run.output.contains("No OS keyring is available"),
        "{}",
        run.output
    );
}

/// What reaches the terminal is cleaned: a service or a keyring error with
/// control bytes cannot move the cursor or retitle the window.
#[test]
fn what_it_prints_carries_no_control_bytes() {
    let store = unlisted(&["Groq"], Some("Groq"));
    let marked = [name("Groq")];
    let inputs = Inputs {
        service: "lulu-coding-agent:/evil\x1b]0;pwned\x07\n\x1b[2Jhome",
        store: &store,
        marked: &marked,
        named: &[],
        named_accounts: &[],
        yes: true,
        interactive: false,
    };
    let mut out = Vec::new();
    forget(&inputs, &mut Cursor::new(String::new()), &mut out);
    let output = String::from_utf8(out).unwrap();
    assert!(
        !output.contains('\x1b') && !output.contains('\x07'),
        "{output:?}"
    );
    assert!(
        output.contains("lulu-coding-agent:/evil]0;pwned [2Jhome"),
        "{output:?}"
    );
}

// --- Without a terminal -----------------------------------------------------------

/// `--yes` is the only way through without a terminal: a stdin that is not a
/// terminal never answers the question, even with a `y` on it (a pipe, a
/// script, `yes |`), and nothing is removed. With `--yes` it goes ahead.
#[test]
fn without_a_terminal_only_yes_goes_ahead() {
    for answer in ["y\n", "yes\n", ""] {
        let store = store_with(&["anthropic"]);
        let run = run_on(&store, &[], &[], false, Stdin::Piped(answer));
        assert_eq!(run.code, 1, "{answer:?}\n{}", run.output);
        assert_eq!(accounts(&store), ["provider:anthropic"], "{answer:?}");
        assert!(
            run.output.contains("stdin is not a terminal")
                && run
                    .output
                    .contains("Pass --yes to remove entries without asking"),
            "{}",
            run.output
        );
        assert!(!run.output.contains("[y/N]"), "{}", run.output);
    }
    let store = store_with(&["anthropic"]);
    let run = run_on(&store, &[], &[], true, Stdin::Piped(""));
    assert_eq!(run.code, 0, "{}", run.output);
    assert!(accounts(&store).is_empty());
}

/// The report never runs on from the prompt's line, whether the answer ended
/// with a newline or was cut off by the end of input.
#[test]
fn the_next_line_does_not_run_on_from_the_prompt() {
    let run = run_with(&store_with(&["anthropic"]), &[], &[], false, "y");
    assert!(
        run.output
            .contains("Remove them? [y/N] \n  removed provider:anthropic"),
        "{:?}",
        run.output
    );
    let run = run_with(&store_with(&["anthropic"]), &[], &[], false, "y\n");
    assert!(
        run.output
            .contains("Remove them? [y/N] \n  removed provider:anthropic"),
        "{:?}",
        run.output
    );
}

// --- The keyring setting ----------------------------------------------------------

/// A `LULU_KEYRING` value this build does not know is refused, not read as "use
/// the OS keyring": the command deletes.
#[test]
fn an_unrecognised_keyring_setting_is_refused() {
    for typo in ["mem", "1", "off", "memory2"] {
        let error = open_source(Some(typo), "lulu-coding-agent:/x")
            .map(|_| ())
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(&format!("LULU_KEYRING={typo} is not recognised"))
                && error.contains("refusing to touch the OS keyring"),
            "{error}"
        );
    }
    for fine in [
        None,
        Some(""),
        Some("memory"),
        Some("Memory"),
        Some("UNAVAILABLE"),
        Some("unavailable"),
    ] {
        assert!(
            open_source(fine, "lulu-coding-agent:/x").is_ok(),
            "{fine:?}"
        );
    }
}

/// A server's secret named by its account is forgotten like a provider, and
/// with nothing named the secrets the keyring lists go with the providers.
#[test]
fn a_server_secret_is_forgotten_by_its_account_or_with_the_rest() {
    let server = "mcp:lulu-tavily/lulu-tavily:TAVILY_API_KEY";
    let other = "mcp:github:GITHUB_TOKEN";
    let store = store_with(&["anthropic"]);
    for account in [server, other] {
        store.set(account, &secret()).expect("a server secret");
    }
    let named = [server.to_owned()];
    let inputs = Inputs {
        service: "lulu-coding-agent:/some/home",
        store: &store,
        marked: &[],
        named: &[],
        named_accounts: &named,
        yes: true,
        interactive: false,
    };
    let mut out = Vec::new();
    assert_eq!(
        forget(&inputs, &mut Cursor::new(String::new()), &mut out),
        0
    );
    let output = String::from_utf8(out).expect("utf-8 output");
    assert!(output.contains(&format!("removed {server}")), "{output}");
    assert_eq!(accounts(&store), [other, "provider:anthropic"], "{output}");

    let run = run_with(&store, &[], &[], true, "");
    assert_eq!(run.code, 0, "{}", run.output);
    assert!(
        run.output.contains(&format!("removed {other}")),
        "{}",
        run.output
    );
    assert!(accounts(&store).is_empty(), "{}", run.output);
}
