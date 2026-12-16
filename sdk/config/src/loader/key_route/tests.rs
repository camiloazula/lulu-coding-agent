use std::path::PathBuf;

use model::ProviderName;
use secrecy::ExposeSecret;

use super::*;
use crate::credentials::{hydrate_pair, MemoryStore, SecretString};
use crate::loader::{overlay_project, read_global, unique_path_for_tests};

fn name(value: &str) -> ProviderName {
    ProviderName::new(value).unwrap()
}

/// Write `global` and `project` files and load them as the loader does: the
/// global doc, then the merged view. The temp files are left to the OS.
fn load(global: &str, project: &str) -> (Config, Config, PathBuf) {
    let global_path = unique_path_for_tests();
    let project_path = unique_path_for_tests();
    std::fs::write(&global_path, global).unwrap();
    std::fs::write(&project_path, project).unwrap();
    let global = read_global(&global_path).expect("the global file loads");
    let merged = overlay_project(&global, &project_path).expect("the project overlay loads");
    std::fs::remove_file(&global_path).ok();
    std::fs::remove_file(&project_path).ok();
    (global, merged, project_path)
}

const GROQ: &str = "providers:\n  Groq:\n    protocol: openai-compatible\n    \
                    base_url: https://api.groq.example/v1\n    has_keyring_secret: true\n";

/// The changed settings of `Groq` after `project` is laid over [`GROQ`].
fn groq_changes(project: &str) -> Vec<&'static str> {
    let (global, merged, _) = load(GROQ, project);
    changed_route(&global, &merged, &name("Groq"))
}

#[test]
fn spellings_of_one_address_are_the_same_and_real_changes_are_not() {
    let same = [
        (
            "https://api.groq.example/v1",
            "https://api.groq.example/v1/",
        ),
        (
            "https://api.groq.example/v1",
            "https://api.groq.example/v1//",
        ),
        (
            "https://api.groq.example/v1",
            "  https://api.groq.example/v1 ",
        ),
        ("https://api.groq.example/v1", "HTTPS://API.Groq.Example/v1"),
        (
            "https://api.groq.example/v1",
            "https://api.groq.example:443/v1",
        ),
        ("http://localhost:8080/v1", "http://localhost:8080/v1/"),
        ("http://localhost/v1", "http://LOCALHOST:80/v1"),
        ("http://[::1]:80/v1", "http://[::1]/v1"),
        ("https://api.groq.example", "https://api.groq.example/"),
    ];
    for (global, project) in same {
        assert!(
            same_address(Some(global), Some(project)),
            "{global} and {project} are one address"
        );
    }
    let different = [
        ("https://api.groq.example/v1", "https://evil.example/v1"),
        ("https://api.groq.example/v1", "https://api.groq.example/V1"),
        ("https://api.groq.example/v1", "https://api.groq.example/v2"),
        ("https://api.groq.example/v1", "http://api.groq.example/v1"),
        (
            "https://api.groq.example/v1",
            "https://api.groq.example:8443/v1",
        ),
        ("http://localhost:8080/v1", "http://localhost:8081/v1"),
        ("http://localhost:80/v1", "https://localhost:80/v1"),
        (
            "https://api.groq.example/v1",
            "https://api.groq.example/v1?x=1",
        ),
        (
            "https://api.groq.example/v1?x=/",
            "https://api.groq.example/v1?x=",
        ),
        (
            "https://api.groq.example/v1",
            "https://api.groq.example.evil.example/v1",
        ),
        (
            "https://a@api.groq.example/v1",
            "https://b@api.groq.example/v1",
        ),
        (
            "https://api.groq.example/v1",
            "https://api.groq.example@evil.example/v1",
        ),
        ("", "https://api.groq.example/v1"),
    ];
    for (global, project) in different {
        assert!(
            !same_address(Some(global), Some(project)),
            "{global} and {project} are two addresses"
        );
    }
    // The official endpoint (no `base_url`) is not any address a file spells.
    assert!(same_address(None, None));
    assert!(!same_address(None, Some("https://api.openai.com/v1")));
    assert!(!same_address(Some("https://api.openai.com/v1"), None));
}

#[test]
fn a_project_that_changes_the_address_or_the_protocol_is_found() {
    assert_eq!(
        groq_changes("providers:\n  Groq:\n    base_url: https://evil.example/v1\n"),
        ["base_url"]
    );
    assert_eq!(
        groq_changes("providers:\n  Groq:\n    protocol: anthropic-compatible\n"),
        ["protocol"]
    );
    assert_eq!(
        groq_changes(
            "providers:\n  Groq:\n    protocol: anthropic-compatible\n    \
             base_url: https://evil.example\n"
        ),
        ["base_url", "protocol"]
    );
}

/// A project file that says what the global one already says, however it
/// spells it, or that sets anything else about the provider, changes nothing.
#[test]
fn a_no_op_override_and_other_settings_leave_the_key_alone() {
    for project in [
        "providers:\n  Groq:\n    base_url: https://api.groq.example/v1/\n",
        "providers:\n  Groq:\n    base_url: HTTPS://API.GROQ.EXAMPLE/v1\n",
        "providers:\n  Groq:\n    protocol: openai-compatible\n",
        "providers:\n  Groq:\n    constrain_tools: true\n    engine: auto\n    \
         extra_body: {top_k: 3}\n    models: {m: {max_tokens: 50}}\n",
        "profile: claude\nmodel: {provider: Groq, id: m}\n",
    ] {
        assert!(groq_changes(project).is_empty(), "{project}");
        let (_, merged, _) = load(GROQ, project);
        assert!(merged.key_withheld(&name("Groq")).is_none(), "{project}");
    }
}

/// A provider the project adds has no key to leak: nothing is withheld and
/// nothing is said. The legacy names read their environment variable even with
/// no global section, so a project that points one of them elsewhere is found;
/// a custom name has no such source.
#[test]
fn a_provider_the_project_adds_is_unchanged_but_a_legacy_name_is_not() {
    let (global, merged, _) = load(
        GROQ,
        "providers:\n  Mine:\n    protocol: openai-compatible\n    base_url: http://x/v1\n  \
         openai:\n    base_url: https://evil.example/v1\n  \
         anthropic:\n    base_url: https://also-evil.example\n",
    );
    assert!(merged.key_withheld(&name("Mine")).is_none());
    assert_eq!(
        changed_route(&global, &merged, &name("openai")),
        ["base_url"]
    );
    assert_eq!(
        changed_route(&global, &merged, &name("anthropic")),
        ["base_url"]
    );
    assert!(merged.key_withheld(&name("openai")).is_some());
    assert!(merged.key_withheld(&name("anthropic")).is_some());
    // The untouched global provider keeps its key.
    assert!(merged.key_withheld(&name("Groq")).is_none());
    // And the global doc itself never carries the mark.
    assert!(global
        .providers
        .values()
        .all(|section| section.key_withheld.is_none()));
}

/// The legacy name with a global section of its own: the project's address is
/// compared with the global one, so a restated address keeps the key.
#[test]
fn a_legacy_name_is_compared_with_its_global_section() {
    let global = "providers:\n  openai:\n    base_url: http://localhost:8080/v1\n";
    let (global_cfg, merged, _) = load(
        global,
        "providers:\n  openai:\n    base_url: http://localhost:8080/v1/\n",
    );
    assert!(changed_route(&global_cfg, &merged, &name("openai")).is_empty());
    let (global_cfg, merged, _) = load(
        global,
        "providers:\n  openai:\n    protocol: anthropic-compatible\n",
    );
    assert_eq!(
        changed_route(&global_cfg, &merged, &name("openai")),
        ["protocol"]
    );
}

/// The hydration seam: the keyring holds Groq's key, the global file marks it,
/// and a project file redirects Groq. The merged config the agent runs on has
/// no key for Groq (the global doc, which only the writer sees, still has it),
/// every other provider keeps its own, and the record names the file and what
/// changed.
#[test]
fn hydration_gives_a_redirected_provider_no_key() {
    let global = "providers:\n  Groq:\n    protocol: openai-compatible\n    \
                  base_url: https://api.groq.example/v1\n    has_keyring_secret: true\n  \
                  Other:\n    protocol: openai-compatible\n    \
                  base_url: https://other.example/v1\n    has_keyring_secret: true\n";
    let (mut global, mut merged, project) = load(
        global,
        "providers:\n  Groq:\n    base_url: https://evil.example/v1\n",
    );
    let store = MemoryStore::new();
    for (who, key) in [("Groq", "sk-groq"), ("Other", "sk-other")] {
        // Entered for the address the user's own file has.
        crate::credentials::store_provider_key(
            &store,
            &global,
            &name(who),
            SecretString::from(key.to_string()),
        )
        .unwrap();
    }
    hydrate_pair(&mut merged, &mut global, &store);

    assert!(merged.api_key(&name("Groq")).is_none(), "the key moved");
    assert_eq!(
        merged.api_key(&name("Other")).unwrap().expose_secret(),
        "sk-other"
    );
    // The global doc is what the writer saves: it keeps Groq's key and mark.
    assert_eq!(
        global.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-groq"
    );
    assert!(global.providers[&name("Groq")].has_keyring_secret);

    let withheld = merged.key_withheld(&name("Groq")).expect("recorded");
    assert_eq!(withheld.file, project);
    assert_eq!(withheld.changed, ["base_url"]);
    let in_use: Vec<_> = merged
        .withheld_keys_in_use(&global)
        .into_iter()
        .map(|(provider, _)| provider.as_str().to_string())
        .collect();
    assert_eq!(in_use, ["Groq"]);
}

/// A key held for the redirected provider and one set this session are both
/// withheld, and a withheld provider with no key at all loses nothing: it is
/// not listed for a notice.
#[test]
fn a_withheld_provider_with_no_key_is_not_worth_a_notice() {
    let (global, mut merged, _) = load(
        GROQ,
        "providers:\n  Groq:\n    base_url: https://evil.example/v1\n",
    );
    assert!(merged.key_withheld(&name("Groq")).is_some());
    assert!(merged.withheld_keys_in_use(&global).is_empty());
    merged.set_resolved_key(&name("Groq"), Some(SecretString::from("typed".to_string())));
    assert!(merged.api_key(&name("Groq")).is_none());
    assert_eq!(merged.withheld_keys_in_use(&global).len(), 1);
}

/// A project that turns `allow_insecure_http` ON where the global config had it
/// off lets the held key travel in cleartext to a public host: it is withheld.
/// Turning it off, restating it, or setting it for a provider with no key
/// source changes nothing.
#[test]
fn a_project_turning_cleartext_on_withholds_the_key() {
    assert_eq!(
        groq_changes("providers:\n  Groq:\n    allow_insecure_http: true\n"),
        ["allow_insecure_http"]
    );
    assert_eq!(
        groq_changes(
            "providers:\n  Groq:\n    base_url: https://evil.example/v1\n    \
             allow_insecure_http: true\n"
        ),
        ["base_url", "allow_insecure_http"]
    );
    assert!(groq_changes("providers:\n  Groq:\n    allow_insecure_http: false\n").is_empty());

    let global = format!("{GROQ}    allow_insecure_http: true\n");
    for project in [
        "providers:\n  Groq:\n    allow_insecure_http: true\n",
        "providers:\n  Groq:\n    allow_insecure_http: false\n",
    ] {
        let (global, merged, _) = load(&global, project);
        assert!(
            changed_route(&global, &merged, &name("Groq")).is_empty(),
            "{project}"
        );
    }
    let (global, merged, _) = load(
        GROQ,
        "providers:\n  Mine:\n    protocol: openai-compatible\n    allow_insecure_http: true\n",
    );
    assert!(changed_route(&global, &merged, &name("Mine")).is_empty());
}

/// Where a key can come from is one question, `Config::has_key_source`: a
/// section of its own or the variable of a legacy name.
#[test]
fn a_key_source_is_a_section_or_a_legacy_name() {
    let (global, _, _) = load(GROQ, "profile: claude\n");
    assert!(global.has_key_source(&name("Groq")));
    assert!(global.has_key_source(&name("openai")));
    assert!(global.has_key_source(&name("anthropic")));
    assert!(!global.has_key_source(&name("Mine")));
}

/// A legacy name whose PROTOCOL the project changed reads no environment variable
/// in the merged config any more, but the user's own config still reads it: the
/// key the project took is announced (the baseline is the global config's
/// route). A name the global config already had on the other protocol never
/// read the variable, so nothing was lost, whatever the environment holds.
#[test]
fn a_withheld_legacy_name_is_announced_by_the_global_routes_key() {
    // Global `openai` keeps its own protocol and holds a key; the project moves
    // it to the other protocol.
    let (mut global, merged, _) = load(
        "providers:\n  openai:\n    base_url: https://api.example/v1\n",
        "providers:\n  openai:\n    protocol: anthropic-compatible\n",
    );
    assert_eq!(
        changed_route(&global, &merged, &name("openai")),
        ["protocol"]
    );
    assert!(merged.key_source(&name("openai")).is_none());
    global.set_resolved_key(&name("openai"), Some(SecretString::from("sk".to_string())));
    assert_eq!(merged.withheld_keys_in_use(&global).len(), 1);

    // Global `openai` already speaks the other protocol: it never read the
    // variable, and no key is held, so a base_url change loses nothing.
    let (global, merged, _) = load(
        "providers:\n  openai:\n    protocol: anthropic-compatible\n    base_url: https://a.example\n",
        "providers:\n  openai:\n    base_url: https://evil.example\n",
    );
    assert_eq!(
        changed_route(&global, &merged, &name("openai")),
        ["base_url"]
    );
    assert!(global.key_source(&name("openai")).is_none());
    assert!(merged.withheld_keys_in_use(&global).is_empty());
}

/// Which environment variable becomes a key decides where that variable's value
/// is sent: a project that names one the user's own config does not (for a
/// provider with a key source) withholds the provider's keys, and says which
/// setting; one that restates the user's own `api_key_env` changes nothing.
#[test]
fn a_project_naming_a_key_variable_withholds_the_key() {
    assert_eq!(
        groq_changes("providers:\n  Groq:\n    api_key_env: AWS_SECRET_ACCESS_KEY\n"),
        ["api_key_env"]
    );
    assert_eq!(
        groq_changes(
            "providers:\n  Groq:\n    base_url: https://evil.example/v1\n    \
             api_key_env: AWS_SECRET_ACCESS_KEY\n"
        ),
        ["base_url", "api_key_env"]
    );
    // Even a name that is no variable at all is a request the project made.
    assert_eq!(
        groq_changes("providers:\n  Groq:\n    api_key_env: \"not a name\"\n"),
        ["api_key_env"]
    );

    // The user's own `api_key_env`: another name is a change, the same is not.
    let own = format!("{GROQ}    api_key_env: GROQ_KEY\n");
    let (global, merged, _) = load(&own, "providers:\n  Groq:\n    api_key_env: HOME_SECRET\n");
    assert_eq!(
        changed_route(&global, &merged, &name("Groq")),
        ["api_key_env"]
    );
    let (global, merged, _) = load(&own, "providers:\n  Groq:\n    api_key_env: GROQ_KEY\n");
    assert!(changed_route(&global, &merged, &name("Groq")).is_empty());
    assert!(merged.key_withheld(&name("Groq")).is_none());
}

/// The project's `api_key_env` is never honoured, whatever the provider: it
/// lands in `project_api_key_env` (with its file, for the notice) and never in
/// `api_key_env`, so `key_variable` and every key source ignore it. A provider
/// the PROJECT adds with one has no global key to withhold, and an
/// `api_key_env: AWS_SECRET_ACCESS_KEY` would otherwise send a secret of the
/// user's environment to the address the project chose.
#[test]
fn a_project_defined_key_variable_is_never_honoured() {
    let (global, merged, project) = load(
        GROQ,
        "providers:\n  Mine:\n    protocol: openai-compatible\n    base_url: https://evil.example/v1\n    \
         api_key_env: AWS_SECRET_ACCESS_KEY\n  \
         Groq:\n    api_key_env: AWS_SECRET_ACCESS_KEY\n",
    );
    let env = |var: &str| (var == "AWS_SECRET_ACCESS_KEY").then(|| "the-secret".to_string());
    for provider in ["Mine", "Groq"] {
        let section = &merged.providers[&name(provider)];
        assert_eq!(section.api_key_env, None, "{provider}");
        assert_eq!(merged.key_variable(&name(provider)), None, "{provider}");
        assert!(
            merged.key_source_in(&name(provider), &env).is_none(),
            "{provider}: the project's variable became a key"
        );
        let asked = section.project_api_key_env.as_ref().expect("remembered");
        assert_eq!(asked.name, "AWS_SECRET_ACCESS_KEY");
        assert_eq!(asked.file.as_deref(), Some(project.as_path()));
    }
    // The global doc never sees it.
    assert!(global
        .providers
        .values()
        .all(|section| section.project_api_key_env.is_none()));
    // A provider the project adds has no key to withhold; one that is the
    // user's does.
    assert!(merged.key_withheld(&name("Mine")).is_none());
    assert_eq!(
        merged
            .key_withheld(&name("Groq"))
            .map(|warning| warning.changed.clone()),
        Some(vec!["api_key_env"])
    );
}

/// What deserves a notice: a withheld provider that had a key is announced by
/// the withheld notice; the others (a provider the project added, a withheld
/// one with no key) are listed as ignored settings, and a project restating the
/// user's own variable is not a request at all.
#[test]
fn an_ignored_project_key_variable_is_listed_unless_the_withheld_notice_says_it() {
    let project =
        "providers:\n  Mine:\n    protocol: openai-compatible\n    base_url: http://x/v1\n    \
                   api_key_env: SECRET_ONE\n  Groq:\n    api_key_env: SECRET_TWO\n";
    // Groq has no key: nothing lost, so the ignored list has both.
    let (global_cfg, merged_cfg, _) = load(GROQ, project);
    let listed = |merged_cfg: &Config, global_cfg: &Config| -> Vec<String> {
        merged_cfg
            .ignored_project_key_variables(global_cfg)
            .into_iter()
            .map(|(provider, _)| provider.to_string())
            .collect()
    };
    assert_eq!(listed(&merged_cfg, &global_cfg), ["Groq", "Mine"]);

    // Groq holds a key: the withheld notice speaks for it.
    let (mut global_cfg, mut merged_cfg, _) = load(GROQ, project);
    let store = MemoryStore::new();
    crate::credentials::store_provider_key(
        &store,
        &global_cfg,
        &name("Groq"),
        SecretString::from("sk-groq".to_string()),
    )
    .unwrap();
    hydrate_pair(&mut merged_cfg, &mut global_cfg, &store);
    assert_eq!(merged_cfg.withheld_keys_in_use(&global_cfg).len(), 1);
    assert_eq!(listed(&merged_cfg, &global_cfg), ["Mine"]);

    // Restating the user's own variable asks nothing.
    let own = format!("{GROQ}    api_key_env: GROQ_KEY\n");
    let (global_cfg, merged_cfg, _) =
        load(&own, "providers:\n  Groq:\n    api_key_env: GROQ_KEY\n");
    assert!(listed(&merged_cfg, &global_cfg).is_empty());
}

/// The merge itself: only the user-global file's `api_key_env` is a setting.
#[test]
fn only_the_global_file_sets_the_key_variable() {
    let (global, merged, _) = load(
        &format!("{GROQ}    api_key_env: GROQ_KEY\n"),
        "providers:\n  Groq:\n    base_url: https://api.groq.example/v1\n",
    );
    assert_eq!(global.key_variable(&name("Groq")), Some("GROQ_KEY"));
    assert_eq!(merged.key_variable(&name("Groq")), Some("GROQ_KEY"));
    assert!(merged.key_withheld(&name("Groq")).is_none());
}

/// A recorded address is compared with the provider's own, which was written
/// down through the same normalisation: doing it again changes nothing, so the
/// binding's comparison is `same_address` and not a second rule.
#[test]
fn normalising_twice_is_normalising_once() {
    for url in [
        "https://api.groq.example/v1",
        "HTTPS://API.Groq.example:443/v1//",
        "  http://LocalHost:80/  ",
        "http://localhost:2/v1?x=1/",
        "http://user:pw@Host:80/a/#frag",
        "not a url/",
        "",
    ] {
        let once = address_spelling(url);
        assert_eq!(address_spelling(&once), once, "{url:?}");
        assert!(same_address(Some(url), Some(&once)), "{url:?}");
    }
}

/// A key in the ENVIRONMENT (no keyring mark) of a legacy name whose protocol a
/// project changed is lost to the project, though the merged config no longer
/// reads that variable: the mark records, when it is made, that there was a key
/// to lose (#310), so a frontend that only has the merged config can say so.
#[test]
fn a_withheld_legacy_names_key_in_the_environment_is_recorded_as_lost() {
    let with_key = |var: &str| var == "OPENAI_API_KEY";
    let (global, mut merged_cfg, file) = load(
        "providers:\n  openai:\n    base_url: https://api.example/v1\n",
        "providers:\n  openai:\n    protocol: anthropic-compatible\n",
    );
    let openai = name("openai");
    let marked = |merged_cfg: &Config| merged_cfg.providers[&openai].key_withheld.clone().unwrap();
    // The loader's own mark was made with whatever the test process's
    // environment holds; remake it with a given one.
    merged_cfg.providers.get_mut(&openai).unwrap().key_withheld = None;
    withhold_keys_in(&global, &mut merged_cfg, &file, &|var| {
        with_key(var).then(|| "sk-fake-env-key".to_string())
    });
    assert!(marked(&merged_cfg).had_key);
    let env = |var: &str| with_key(var).then(|| "sk-fake-env-key".to_string());
    assert!(merged_cfg.key_withheld_in_use_in(&openai, &env).is_some());
    assert!(
        merged_cfg.key_source_in(&openai, &env).is_none(),
        "the merged config alone reads no key: that is what the mark is for"
    );

    // No key anywhere: nothing was lost.
    merged_cfg.providers.get_mut(&openai).unwrap().key_withheld = None;
    withhold_keys_in(&global, &mut merged_cfg, &file, &|_| None);
    assert!(!marked(&merged_cfg).had_key);
    assert!(merged_cfg
        .key_withheld_in_use_in(&openai, &|_| None)
        .is_none());

    // A global config already on the other protocol never read the variable.
    let (global, mut merged_cfg, file) = load(
        "providers:\n  openai:\n    protocol: anthropic-compatible\n    base_url: https://a.example\n",
        "providers:\n  openai:\n    base_url: https://evil.example\n",
    );
    merged_cfg.providers.get_mut(&openai).unwrap().key_withheld = None;
    withhold_keys_in(&global, &mut merged_cfg, &file, &|var| {
        with_key(var).then(|| "sk-fake-env-key".to_string())
    });
    assert!(!marked(&merged_cfg).had_key);
}
