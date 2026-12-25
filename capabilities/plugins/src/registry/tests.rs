//! The plugin registry: its index read and searched, its label, names, and a bad index.

use super::*;

const INDEX: &str = r#"{
        "version": 1,
        "plugins": {
            "alpha": {"description": "Gates the shell", "versions": ["0.1.0", "0.10.0", "0.9.0"],
                      "hooks": ["before_tool"], "language": "rust"},
            "beta": {"description": "Chrome", "repository": "https://x/y.git", "subdir": "b",
                     "hooks": ["after_tool"], "language": "typescript"},
            "gamma": {"repository": "https://x/z.git"}
        }
    }"#;

#[test]
fn an_index_is_read_and_searched() {
    let index = Index::parse(INDEX).unwrap();
    assert_eq!(index.plugins.len(), 3);
    assert_eq!(index.plugins["alpha"].latest(), Some("0.10.0"));
    assert_eq!(index.plugins["gamma"].latest(), None);
    let names = |words: &[&str]| -> Vec<&str> {
        let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
        index
            .search(&words)
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    };
    assert_eq!(names(&["shell"]), ["alpha"]);
    assert_eq!(names(&["CHROME"]), ["beta"]);
    assert_eq!(names(&["typescript", "after_tool"]), ["beta"]);
    assert_eq!(names(&["shell", "chrome"]), Vec::<&str>::new());
    assert_eq!(names(&[]), ["alpha", "beta", "gamma"]);
    let line = search_line("alpha", &index.plugins["alpha"]);
    assert_eq!(
        line,
        "alpha  0.10.0  hooks: before_tool  language: rust  Gates the shell"
    );
}

#[test]
fn a_registry_is_labelled_owner_slash_name() {
    for (url, label) in [
        (
            "https://github.com/camiloazula/lulu-coding-agents-plugins.git",
            "camiloazula/lulu-coding-agents-plugins",
        ),
        ("git@github.com:owner/repo.git", "owner/repo"),
        ("/tmp/registry", "/tmp/registry"),
        ("https://host/a/b/c.git", "https://host/a/b/c"),
    ] {
        assert_eq!(super::label(url), label, "{url}");
    }
}

#[test]
fn a_name_resolves_to_a_repository_folder_and_tag() {
    let index = Index::parse(INDEX).unwrap();
    let registry = "https://reg/r.git";
    assert_eq!(
        index
            .source_of("alpha", None, registry)
            .map_err(|error| error.to_string()),
        Ok(Source::Git {
            url: registry.into(),
            subdir: Some("alpha".into()),
            git_ref: None
        })
    );
    assert_eq!(
        index
            .source_of("beta", Some("1.2.3"), registry)
            .map_err(|error| error.to_string()),
        Ok(Source::Git {
            url: "https://x/y.git".into(),
            subdir: Some("b".into()),
            git_ref: Some("beta/v1.2.3".into())
        })
    );
    // Another repository with no subdir: its root.
    assert_eq!(
        index
            .source_of("gamma", None, registry)
            .map_err(|error| error.to_string()),
        Ok(Source::Git {
            url: "https://x/z.git".into(),
            subdir: None,
            git_ref: None
        })
    );
    assert!(index.source_of("nope", None, registry).is_err());
}

#[test]
fn a_bad_index_is_refused_with_its_reason() {
    for bad in [
        "not json",
        r#"{"version": 2, "plugins": {}}"#,
        r#"{"plugins": {}}"#,
        r#"{"version": 1, "plugins": {"Bad Name": {}}}"#,
        // A field this lulu does not know: a misspelt `subdir` must not
        // quietly install the repository's root instead.
        r#"{"version": 1, "plugins": {"a": {"subdirr": "plugins/a"}}}"#,
        r#"{"version": 1, "plugins": {}, "mirror": "https://x/y.git"}"#,
        r#"{"version": 1, "plugins": {"a": {"subdir": "../up"}}}"#,
        r#"{"version": 1, "plugins": {"a": {"subdir": "/abs"}}}"#,
        r#"{"version": 1, "plugins": {"a": {"repository": "--upload-pack=x"}}}"#,
        r#"{"version": 1, "plugins": {"a": {"repository": " "}}}"#,
    ] {
        assert!(Index::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_registry_address_is_labelled_without_its_token() {
    for (url, label) in [
        ("https://me:secret@github.com/owner/repo.git", "owner/repo"),
        ("https://secret@host/a/b/c.git", "https://host/a/b/c"),
    ] {
        assert_eq!(super::label(url), label, "{url}");
    }
}
