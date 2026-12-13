//! Minted session ids: always valid, the project slug, and no collision.

use super::*;
use capabilities_core::spill::is_safe_session_id;
use std::collections::HashSet;
use std::sync::{Arc, Barrier};

/// A minted id must always pass id validation — including for a directory
/// name with spaces or non-ASCII codepoints, which `slugify` collapses to
/// ASCII.
#[test]
fn mint_session_id_is_always_valid() {
    for dir in [
        "/tmp/plain-project",
        "/tmp/with spaces",
        "/tmp/café-résumé",
        "/tmp/日本語",
        "/tmp/....",
        "/",
    ] {
        let id = mint_session_id(Path::new(dir));
        assert!(
            is_safe_session_id(&id),
            "minted id {id:?} for {dir:?} must pass id validation"
        );
        let (_, uuid) = id.rsplit_once('-').expect("minted id has UUID suffix");
        assert!(
            Uuid::parse_str(uuid).is_ok(),
            "minted id {id:?} must end in a UUID"
        );
    }
}

#[test]
fn mint_session_id_caps_and_sanitizes_project_slug() {
    let id = mint_session_id(Path::new(
        "/tmp/a very long project name with spaces and punctuation!!!",
    ));
    let slug = id
        .split('-')
        .skip(2)
        .collect::<Vec<_>>()
        .join("-")
        .rsplit_once('-')
        .map(|(slug, _)| slug.to_string())
        .unwrap();
    assert!(slug.len() <= 24, "slug {slug:?} must be capped");
    assert!(!slug.contains(' '));
    assert!(slug.starts_with("a-very-long-project"));
}

#[test]
fn repeatedly_minted_session_ids_do_not_collide() {
    const SAMPLE_SIZE: usize = 4_096;
    let ids: HashSet<_> = (0..SAMPLE_SIZE)
        .map(|_| mint_session_id(Path::new("/tmp/same-project")))
        .collect();
    assert_eq!(ids.len(), SAMPLE_SIZE);
}

#[test]
fn concurrently_minted_session_ids_do_not_collide() {
    const WORKERS: usize = 8;
    const IDS_PER_WORKER: usize = 512;
    let start = Arc::new(Barrier::new(WORKERS));
    let workers: Vec<_> = (0..WORKERS)
        .map(|_| {
            let start = Arc::clone(&start);
            std::thread::spawn(move || {
                start.wait();
                (0..IDS_PER_WORKER)
                    .map(|_| mint_session_id(Path::new("/tmp/same-project")))
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    let ids: HashSet<_> = workers
        .into_iter()
        .flat_map(|worker| worker.join().expect("mint worker completes"))
        .collect();
    assert_eq!(ids.len(), WORKERS * IDS_PER_WORKER);
}
