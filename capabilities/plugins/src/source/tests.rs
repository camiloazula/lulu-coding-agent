//! Where a plugin is added from: arguments, repositories and release tags.

use super::*;

/// [`Source::parse`], its error in the words a person reads.
fn parse(arg: &str) -> Result<Source, String> {
    Source::parse(arg).map_err(|error| error.to_string())
}

fn git(url: &str, subdir: Option<&str>, git_ref: Option<&str>) -> Source {
    Source::Git {
        url: url.to_owned(),
        subdir: subdir.map(str::to_owned),
        git_ref: git_ref.map(str::to_owned),
    }
}

#[test]
fn an_argument_is_a_name_a_folder_or_a_repository() {
    assert_eq!(
        parse("lulu-chrome"),
        Ok(Source::Name {
            name: "lulu-chrome".into(),
            tag: None
        })
    );
    assert_eq!(
        parse("lulu-chrome@0.2.0"),
        Ok(Source::Name {
            name: "lulu-chrome".into(),
            tag: Some("0.2.0".into())
        })
    );
    for path in [
        "./thing",
        "../thing",
        "/abs/thing",
        "dir/thing",
        "Thing",
        ".",
    ] {
        assert_eq!(parse(path), Ok(Source::Path(PathBuf::from(path))));
    }
    assert_eq!(
        parse("https://example.com/a/b.git"),
        Ok(git("https://example.com/a/b.git", None, None))
    );
    assert_eq!(
        parse("git@example.com:a/b.git#plug@0.3.0"),
        Ok(git(
            "git@example.com:a/b.git",
            Some("plug"),
            Some("plug/v0.3.0")
        ))
    );
    // A local folder with a fragment is a repository to clone.
    assert_eq!(
        parse("/tmp/repo#plugins/plug@v1.0.0"),
        Ok(git("/tmp/repo", Some("plugins/plug"), Some("plug/v1.0.0")))
    );
    // A whole tag name, and a tag with no plugin to prefix it.
    assert_eq!(
        parse("/tmp/repo#plug@other/v2"),
        Ok(git("/tmp/repo", Some("plug"), Some("other/v2")))
    );
    assert_eq!(
        parse("file:///tmp/repo#@v9"),
        Ok(git("file:///tmp/repo", None, Some("v9")))
    );
}

#[test]
fn a_bad_argument_is_said_plainly() {
    for bad in [
        "",
        "   ",
        "#plug",
        "name#plug",
        "https://x/y.git#../up",
        "https://x/y.git#/abs",
        "https://x/y.git#plug@",
        "-oops#plug",
    ] {
        assert!(parse(bad).is_err(), "{bad:?} should be refused");
    }
}

#[test]
fn a_repository_names_its_root_plugin() {
    assert_eq!(
        repository_name("https://github.com/me/lulu-x.git").as_deref(),
        Some("lulu-x")
    );
    assert_eq!(
        repository_name("git@github.com:me/lulu-x").as_deref(),
        Some("lulu-x")
    );
    assert_eq!(repository_name("/tmp/a/lulu-x/").as_deref(), Some("lulu-x"));
    assert_eq!(repository_name("/"), None);
}

#[test]
fn a_tag_is_the_plugins_release_tag() {
    assert_eq!(release_ref(Some("p"), "1.2.3"), "p/v1.2.3");
    assert_eq!(release_ref(Some("p"), "v1.2.3"), "p/v1.2.3");
    assert_eq!(release_ref(Some("p"), "q/v1"), "q/v1");
    assert_eq!(release_ref(None, "v1"), "v1");
}
