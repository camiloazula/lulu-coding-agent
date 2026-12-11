//! The engine fixtures (`tests/fixtures/engines/<engine>/`) are recorded
//! answers the engine adapters are tested against. Each one says where it
//! came from, so a fixture built from an engine's docs or source can later be
//! swapped for a live recording (`docs/design/engines.md`, "Fixtures").

#![expect(
    clippy::expect_used,
    reason = "test harness: an unreadable fixture should fail the test loudly"
)]

use std::path::{Path, PathBuf};

const PROVENANCES: [&str; 3] = ["docs", "source", "live"];

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/engines")
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).expect("read a fixtures directory") {
        let path = entry.expect("read a fixtures entry").path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.push(path);
        }
    }
    found.sort();
    found
}

fn is_sidecar(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "provenance")
}

/// Every fixture has a `.provenance` sidecar of three lines: where it came
/// from (`docs`, `source` or `live`, optionally followed by a note), the
/// engine version, and the URL or source path.
#[test]
fn every_engine_fixture_says_where_it_came_from() {
    let all = files(&fixtures_dir());
    let fixtures: Vec<&PathBuf> = all.iter().filter(|path| !is_sidecar(path)).collect();
    assert!(!fixtures.is_empty(), "no engine fixtures found");
    for fixture in fixtures {
        let mut sidecar = fixture.clone().into_os_string();
        sidecar.push(".provenance");
        let sidecar = PathBuf::from(sidecar);
        let text = std::fs::read_to_string(&sidecar)
            .unwrap_or_else(|_| panic!("{} has no .provenance sidecar", fixture.display()));
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.len() >= 3, "{}: three lines", sidecar.display());
        let kind = lines[0]
            .strip_prefix("provenance: ")
            .and_then(|rest| rest.split_whitespace().next())
            .unwrap_or_default();
        assert!(
            PROVENANCES.contains(&kind),
            "{}: provenance is one of {PROVENANCES:?}, got {:?}",
            sidecar.display(),
            lines[0]
        );
        assert!(
            lines[1].starts_with("version: ") && lines[1].len() > "version: ".len(),
            "{}: second line names the version",
            sidecar.display()
        );
        assert!(
            lines[2].starts_with("from: ") && lines[2].len() > "from: ".len(),
            "{}: third line names the source",
            sidecar.display()
        );
    }
}

/// No sidecar is left without its fixture.
#[test]
fn every_provenance_sidecar_has_its_fixture() {
    for sidecar in files(&fixtures_dir())
        .iter()
        .filter(|path| is_sidecar(path))
    {
        let fixture = sidecar.with_extension("");
        assert!(
            fixture.exists(),
            "{} describes a missing fixture",
            sidecar.display()
        );
    }
}

/// A `.json` fixture is JSON: an adapter test that cannot parse its fixture
/// would test nothing.
#[test]
fn every_json_engine_fixture_parses() {
    for path in files(&fixtures_dir())
        .iter()
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
    {
        let text = std::fs::read_to_string(path).expect("read a JSON fixture");
        serde_json::from_str::<serde_json::Value>(&text)
            .unwrap_or_else(|error| panic!("{} is not JSON: {error}", path.display()));
    }
}
