//! `lulu plugin add <name>` from a registry that is a local git repository:
//! the pinned commit is what is installed, and what the registry does not
//! vouch for is refused with nothing installed.
#![expect(
    clippy::unwrap_used,
    reason = "tests: a failed step should fail the test loudly"
)]

#[expect(dead_code, reason = "each test target uses its own part of it")]
mod registry_repo;

use capability_plugins::install::{self, AddReport, InstallError};
use capability_plugins::{Scope, Source};
use registry_repo::Registry;
use serde_json::json;

async fn add(registry: &Registry, name: &str) -> Result<AddReport, InstallError> {
    install::add(install::AddRequest {
        source: &Source::Name {
            name: name.to_owned(),
            tag: None,
        },
        registry: &registry.address(),
        roots: &registry.roots,
        scope: Scope::Global,
        force: false,
        secret_env: &[],
        sandbox: None,
    })
    .await
}

/// `alpha` 0.1.0, listed, committed and tagged; its commit.
fn released() -> (Registry, String) {
    let registry = Registry::new();
    registry.plugin("alpha", "0.1.0");
    registry.file("alpha/note", "released");
    registry.index(&json!({"alpha": {"versions": ["0.1.0"]}}));
    let commit = registry.commit();
    registry.tag("alpha/v0.1.0");
    (registry, commit)
}

fn installed_note(registry: &Registry) -> Option<String> {
    std::fs::read_to_string(registry.home.join("plugins/alpha/note")).ok()
}

#[tokio::test]
async fn the_pinned_commit_is_installed_though_its_tag_and_branch_moved() {
    let (registry, commit) = released();
    registry.pins(&json!({"alpha": {"0.1.0": commit}}));
    registry.file("alpha/note", "moved");
    registry.commit();
    registry.tag("alpha/v0.1.0");

    add(&registry, "alpha").await.unwrap();
    assert_eq!(installed_note(&registry).as_deref(), Some("released"));
}

#[tokio::test]
async fn a_registry_without_pins_installs_the_release_tag() {
    let (registry, _) = released();
    registry.file("alpha/note", "after the tag");
    registry.commit();

    add(&registry, "alpha").await.unwrap();
    assert_eq!(installed_note(&registry).as_deref(), Some("released"));
}

#[tokio::test]
async fn a_pin_to_another_versions_commit_installs_nothing() {
    let (registry, old) = released();
    registry.plugin("alpha", "0.2.0");
    registry.index(&json!({"alpha": {"versions": ["0.2.0", "0.1.0"]}}));
    registry.pins(&json!({"alpha": {"0.2.0": old}}));
    registry.commit();

    let error = add(&registry, "alpha").await.unwrap_err();
    assert_eq!(
        error.to_string(),
        "alpha 0.2.0 was asked for, and the plugin.json fetched says 0.1.0: nothing was installed"
    );
    assert_eq!(installed_note(&registry), None);
}

#[tokio::test]
async fn a_listed_release_with_no_pin_is_not_installed_from_its_tag() {
    let (registry, _) = released();
    registry.pins(&json!({}));
    registry.commit();

    let error = add(&registry, "alpha").await.unwrap_err();
    assert!(error
        .to_string()
        .starts_with("the registry lists alpha 0.1.0"));
    assert_eq!(installed_note(&registry), None);
}

#[tokio::test]
async fn a_broken_pins_file_is_an_error_and_not_a_fall_back_to_the_tag() {
    let (registry, _) = released();
    registry.file("pins.json", "{");
    registry.commit();

    let error = add(&registry, "alpha").await.unwrap_err();
    assert!(
        error.to_string().starts_with("pins.json is not a list"),
        "{error}"
    );
    assert_eq!(installed_note(&registry), None);
}

#[tokio::test]
async fn a_listed_repository_over_an_unchecked_transport_is_refused() {
    let (registry, _) = released();
    registry.index(&json!({"alpha": {"repository": "git://example.com/a.git"}}));
    registry.commit();

    let error = add(&registry, "alpha").await.unwrap_err();
    assert!(
        error.to_string().contains("which is fetched over git"),
        "{error}"
    );
    assert_eq!(installed_note(&registry), None);
}
