//! The plan and the launcher's failure words. What a sandboxed command can and
//! cannot do is `tests/sandbox.rs`, a test binary that is its own launcher.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::path::{Path, PathBuf};

use super::{failure_mark, launcher_failure, Plan, PlanInput, Settings, FAILURE_EXIT};

mod credentials;
mod grants;
mod plans;
mod plugin_programs;
mod settings;

struct Dirs {
    _root: tempfile::TempDir,
    source: PathBuf,
    home: PathBuf,
    temp: PathBuf,
    lulu_home: PathBuf,
}

/// The fixture's folders, under the build's `target` (ignored) rather than
/// the system's temp folder: a plan grants every command the temp folder
/// (`/tmp` on Linux), and a home under it would be writable.
fn dirs() -> Dirs {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    std::fs::create_dir_all(&target).unwrap();
    let root = tempfile::Builder::new()
        .prefix("sandbox-plan-")
        .tempdir_in(&target)
        .unwrap();
    // As the file system names it (`/var` is `/private/var` on macOS), which
    // is how a plan names every path.
    let base = root.path().canonicalize().unwrap();
    let source = base.join("project");
    let home = base.join("home");
    let temp = base.join("tmp");
    let lulu_home = home.join(".lulu");
    for dir in [&source, &home, &temp, &lulu_home] {
        std::fs::create_dir_all(dir).unwrap();
    }
    Dirs {
        _root: root,
        source,
        home,
        temp,
        lulu_home,
    }
}

fn plan(dirs: &Dirs, settings: &Settings) -> Plan {
    let sources = vec![dirs.source.clone()];
    Plan::new(
        "/bin/sh".into(),
        vec!["-c".into(), "true".into()],
        &PlanInput {
            sources: &sources,
            settings,
            home: Some(dirs.home.clone()),
            account_home: None,
            lulu_home: Some(dirs.lulu_home.clone()),
            temp: dirs.temp.clone(),
        },
    )
}

/// A plugin's two folders under the Lulu home, made.
fn plugin_folders(dirs: &Dirs) -> (PathBuf, PathBuf) {
    let root = dirs.lulu_home.join("plugins/demo");
    let data = dirs.lulu_home.join("plugins/data/demo");
    for dir in [&root, &data] {
        std::fs::create_dir_all(dir).unwrap();
    }
    (root, data)
}

fn program_plan(dirs: &Dirs, settings: &Settings, access: &super::ProgramAccess) -> Plan {
    Plan::for_program(
        "npx".into(),
        vec!["-y".into(), "server".into()],
        &PlanInput {
            sources: &[],
            settings,
            home: Some(dirs.home.clone()),
            account_home: None,
            lulu_home: Some(dirs.lulu_home.clone()),
            temp: dirs.temp.clone(),
        },
        access,
    )
}
