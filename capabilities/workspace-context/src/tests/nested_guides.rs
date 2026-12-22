//! Nested guides, the project's guide scope, the fallback to the other
//! convention's file, and what the prompt says of them (issue 891).

use capabilities_core::workspace_fs::slash_spelled;
use capabilities_core::{
    Capability, CapabilityContext, Held, ToolGate, ToolGates, ToolResultHooks,
};
use config::{GuideScope, Profile};
use serde_json::{json, Value};

use crate::WorkspaceContextCapability;

const OK: &str = r#"{"code":"ok","data":{}}"#;

/// A workspace over `dirs` (the first is the primary) and the capability
/// configured over it under `profile` with `scope`, and a session in it.
fn over(
    dirs: &[&std::path::Path],
    profile: Profile,
    scope: GuideScope,
    fallback: bool,
) -> (WorkspaceContextCapability, CapabilityContext) {
    let capability = WorkspaceContextCapability::default();
    let dirs: Vec<_> = dirs.iter().map(|dir| dir.to_path_buf()).collect();
    capability.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(dirs.clone())
            .with_guide_scope(scope),
    );
    let mut cfg = config::Config::default();
    cfg.set_profile(profile);
    cfg.set_capability_config_value("workspace-context", "guide_fallback", json!(fallback));
    capability.configure(&cfg);
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = std::sync::Arc::from(dirs);
    (capability, ctx)
}

fn file(root: &std::path::Path, path: &str, body: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

/// A canonical temporary folder (the real path, as a guide is named by it).
fn folder() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let real = dunce::canonicalize(dir.path()).unwrap();
    (dir, real)
}

async fn write(
    capability: &WorkspaceContextCapability,
    ctx: &CapabilityContext,
    path: &str,
) -> ToolGate {
    capability
        .before_tool(ctx, "write", false, &mut json!({ "path": path }))
        .await
}

async fn read(capability: &WorkspaceContextCapability, ctx: &CapabilityContext, path: &str) {
    capability
        .after_tool(ctx, "read", &json!({ "path": path }), &mut OK.to_string())
        .await;
}

fn reason(gate: ToolGate) -> (String, Option<Held>) {
    match gate {
        ToolGate::Deny { reason, held, .. } => (reason, held),
        other => panic!("expected a hold, got {other:?}"),
    }
}

fn proceeds(gate: &ToolGate) -> bool {
    matches!(gate, ToolGate::Proceed)
}

/// A file with a guide above it waits for the root guide and the nearest one,
/// in one refusal that names both; each read lifts its part.
#[tokio::test]
async fn a_nested_file_waits_for_the_root_guide_and_the_nearest_one() {
    let (_dir, root) = folder();
    file(&root, "AGENTS.md", "root");
    file(&root, "web/AGENTS.md", "web");
    file(&root, "web/ui/AGENTS.md", "ui");
    file(&root, "web/ui/deep/x.ts", "");
    let (capability, ctx) = over(&[&root], Profile::Agents, GuideScope::Primary, true);

    let (text, held) = reason(write(&capability, &ctx, "web/ui/deep/y.ts").await);
    assert!(
        text.contains("`AGENTS.md` and `web/ui/AGENTS.md`"),
        "the root and the nearest, not the one between: {text}"
    );
    assert!(
        !text.contains("root") && !text.contains("web/AGENTS.md"),
        "{text}"
    );
    let Some(Held::GuideFirst(files)) = held else {
        panic!("{held:?}");
    };
    assert_eq!(files.as_str(), "AGENTS.md and web/ui/AGENTS.md");

    read(&capability, &ctx, "AGENTS.md").await;
    let (text, _) = reason(write(&capability, &ctx, "web/ui/deep/y.ts").await);
    assert!(
        text.contains("`web/ui/AGENTS.md`") && !text.contains("and"),
        "{text}"
    );
    read(&capability, &ctx, "web/ui/AGENTS.md").await;
    assert!(proceeds(
        &write(&capability, &ctx, "web/ui/deep/y.ts").await
    ));
}

/// A file with no guide above it but the root's needs only the root's, and a
/// guide of a sibling folder is not its nearest.
#[tokio::test]
async fn a_file_with_no_nested_guide_needs_only_the_root_guide() {
    let (_dir, root) = folder();
    file(&root, "AGENTS.md", "root");
    file(&root, "web/AGENTS.md", "web");
    file(&root, "api/main.rs", "");
    let (capability, ctx) = over(&[&root], Profile::Agents, GuideScope::Primary, true);

    let (text, _) = reason(write(&capability, &ctx, "api/y.rs").await);
    assert!(
        text.contains("`AGENTS.md`") && !text.contains("web"),
        "{text}"
    );
    read(&capability, &ctx, "AGENTS.md").await;
    assert!(proceeds(&write(&capability, &ctx, "api/y.rs").await));
    assert!(
        !proceeds(&write(&capability, &ctx, "web/y.ts").await),
        "web has its own"
    );
}

/// A guide is known by its path: a source folder's `AGENTS.md` unlocks
/// nothing in the primary, and with the primary scope the source folder's
/// files wait for nothing.
#[tokio::test]
async fn a_guide_is_known_by_its_path_not_its_name() {
    let (_a, primary) = folder();
    let (_b, source) = folder();
    file(&primary, "AGENTS.md", "primary");
    file(&source, "AGENTS.md", "source");
    // Primary scope: the source folder's guide counts for nothing.
    let (capability, ctx) = over(
        &[&primary, &source],
        Profile::Agents,
        GuideScope::Primary,
        true,
    );
    let in_source = source.join("lib.rs").display().to_string();
    assert!(proceeds(&write(&capability, &ctx, &in_source).await));
    // Reading the source's guide does not unlock the primary.
    read(
        &capability,
        &ctx,
        &source.join("AGENTS.md").display().to_string(),
    )
    .await;
    assert!(!proceeds(&write(&capability, &ctx, "lib.rs").await));

    // All: the source folder's files wait for their folder's guide, named by
    // its path, and the primary's reading does not unlock them.
    let (capability, ctx) = over(&[&primary, &source], Profile::Agents, GuideScope::All, true);
    read(&capability, &ctx, "AGENTS.md").await;
    assert!(proceeds(&write(&capability, &ctx, "lib.rs").await));
    let (text, _) = reason(write(&capability, &ctx, &in_source).await);
    assert!(
        text.contains(&slash_spelled(&source.join("AGENTS.md"))),
        "{text}"
    );
    read(
        &capability,
        &ctx,
        &source.join("AGENTS.md").display().to_string(),
    )
    .await;
    assert!(proceeds(&write(&capability, &ctx, &in_source).await));
}

/// A repository nested in a folder (a submodule) is another author's, as a
/// source folder is: with `all` it is a root of its own, needing its own root
/// guide and the nearest one and not the outer folder's; with `primary` its
/// files wait for nothing.
#[tokio::test]
async fn a_nested_repository_is_a_root_of_its_own_with_all_and_free_with_primary() {
    let (_dir, root) = folder();
    file(&root, "AGENTS.md", "root");
    file(&root, "vendor/lib/AGENTS.md", "lib");
    file(&root, "vendor/lib/src/AGENTS.md", "src");
    file(&root, "vendor/lib/.git", "gitdir: ../../.git/modules/lib\n");
    file(&root, "vendor/other/x.rs", "");

    let (capability, ctx) = over(&[&root], Profile::Agents, GuideScope::Primary, true);
    assert!(
        proceeds(&write(&capability, &ctx, "vendor/lib/src/x.rs").await),
        "primary: the nested repository's files wait for nothing, not even the outer guide"
    );
    assert!(!proceeds(
        &write(&capability, &ctx, "vendor/other/y.rs").await
    ));

    let (capability, ctx) = over(&[&root], Profile::Agents, GuideScope::All, true);
    let (text, _) = reason(write(&capability, &ctx, "vendor/lib/src/x.rs").await);
    assert!(
        text.contains("`vendor/lib/AGENTS.md` and `vendor/lib/src/AGENTS.md`")
            && !text.contains("`AGENTS.md`"),
        "its own root and the nearest, not the outer root: {text}"
    );
    read(&capability, &ctx, "vendor/lib/AGENTS.md").await;
    read(&capability, &ctx, "vendor/lib/src/AGENTS.md").await;
    assert!(proceeds(
        &write(&capability, &ctx, "vendor/lib/src/x.rs").await
    ));
    // The outer folder's other files still wait for the outer root guide.
    assert!(!proceeds(
        &write(&capability, &ctx, "vendor/other/y.rs").await
    ));
}

/// A source folder listed inside the primary is source-level too: its files
/// wait for nothing under `primary`, and for its own guide under `all`.
#[tokio::test]
async fn a_source_folder_inside_the_primary_is_source_level() {
    let (_dir, root) = folder();
    file(&root, "AGENTS.md", "root");
    file(&root, "lib/AGENTS.md", "lib");
    let lib = root.join("lib");

    let (capability, ctx) = over(&[&root, &lib], Profile::Agents, GuideScope::Primary, true);
    assert!(proceeds(&write(&capability, &ctx, "lib/x.rs").await));
    assert!(!proceeds(&write(&capability, &ctx, "y.rs").await));

    let (capability, ctx) = over(&[&root, &lib], Profile::Agents, GuideScope::All, true);
    let (text, _) = reason(write(&capability, &ctx, "lib/x.rs").await);
    assert!(
        text.contains(&slash_spelled(&lib.join("AGENTS.md"))) || text.contains("`lib/AGENTS.md`"),
        "{text}"
    );
    assert!(!text.contains("`AGENTS.md`"), "{text}");
}

/// A guide that is a link to the profile's own file is not a fallback: the
/// setting that turns the fallback off does not hide it.
#[cfg(unix)]
#[tokio::test]
async fn a_link_to_the_profiles_own_file_is_not_a_fallback() {
    let (_dir, root) = folder();
    file(&root, "AGENTS.md", "real");
    std::os::unix::fs::symlink(root.join("AGENTS.md"), root.join("CLAUDE.md")).unwrap();
    // Under `claude`, `CLAUDE.md` is the profile's own name and leads to
    // `AGENTS.md`: found, and not a fallback, with the fallback off.
    let (capability, ctx) = over(&[&root], Profile::Claude, GuideScope::Primary, false);
    let (text, _) = reason(write(&capability, &ctx, "x.rs").await);
    assert!(text.contains("`AGENTS.md`"), "{text}");
    let block = crate::tests::injected_block(&capability, &ctx).await;
    assert!(!block.contains("not CLAUDE.md"), "{block}");
    // Under `agents` with the fallback off nothing is named but the file.
    let (capability, ctx) = over(&[&root], Profile::Agents, GuideScope::Primary, false);
    assert!(!proceeds(&write(&capability, &ctx, "x.rs").await));
}

/// The folder with the other convention's file only: it stands in unless the
/// fallback is off, for the root and for a nested one.
#[tokio::test]
async fn the_other_conventions_file_stands_in_unless_the_fallback_is_off() {
    let (_dir, root) = folder();
    file(&root, "CLAUDE.md", "root");
    file(&root, "web/CLAUDE.md", "web");
    let (capability, ctx) = over(&[&root], Profile::Agents, GuideScope::Primary, true);
    let (text, _) = reason(write(&capability, &ctx, "web/a.ts").await);
    assert!(text.contains("`CLAUDE.md` and `web/CLAUDE.md`"), "{text}");
    let block = crate::tests::injected_block(&capability, &ctx).await;
    assert!(
        block.contains("`CLAUDE.md`") && block.contains("not AGENTS.md"),
        "{block}"
    );

    let (capability, ctx) = over(&[&root], Profile::Agents, GuideScope::Primary, false);
    assert!(proceeds(&write(&capability, &ctx, "web/a.ts").await));
    let block = crate::tests::injected_block(&capability, &ctx).await;
    assert!(!block.contains("Project guide"), "{block}");
}

/// A guide that is a link to another file of the same folder is that file,
/// which is what the `read` tool can read; a link out of the folder is no
/// guide.
#[cfg(unix)]
#[tokio::test]
async fn a_symlinked_guide_is_the_file_it_links_to() {
    let (_dir, root) = folder();
    let (_other, outside) = folder();
    file(&root, "AGENTS.md", "real");
    std::os::unix::fs::symlink(root.join("AGENTS.md"), root.join("CLAUDE.md")).unwrap();
    file(&root, "web/AGENTS.md", "web");
    std::os::unix::fs::symlink(outside.join("elsewhere.md"), root.join("web/CLAUDE.md")).unwrap();
    file(&outside, "elsewhere.md", "outside");
    let (capability, ctx) = over(&[&root], Profile::Claude, GuideScope::Primary, true);

    let (text, _) = reason(write(&capability, &ctx, "web/a.ts").await);
    // The root names the real file; the link out of the folder is skipped
    // for the folder's own file.
    assert!(text.contains("`AGENTS.md` and `web/AGENTS.md`"), "{text}");
    read(&capability, &ctx, "AGENTS.md").await;
    read(&capability, &ctx, "web/AGENTS.md").await;
    assert!(proceeds(&write(&capability, &ctx, "web/a.ts").await));
}

/// The block is the same bytes whatever the tree below a root holds, and the
/// subfolder line is the same for every workspace of a profile.
#[tokio::test]
async fn the_block_does_not_depend_on_what_is_below_the_root() {
    let (_dir, root) = folder();
    file(&root, "AGENTS.md", "root");
    let (capability, ctx) = over(&[&root], Profile::Agents, GuideScope::Primary, true);
    let before = crate::tests::injected_block(&capability, &ctx).await;
    file(&root, "a/b/c/AGENTS.md", "deep");
    file(&root, "z/AGENTS.md", "z");
    let after = crate::tests::injected_block(&capability, &ctx).await;
    assert_eq!(before, after, "a guide added below a root changes nothing");
    assert!(
        before.contains(
            "- Subfolders may have their own `AGENTS.md`; lulu asks you to read it before you \
             change files there"
        ),
        "{before}"
    );
    // And the walk is on write only: configuring over a tree of many folders
    // reads only the root's names.
    let (capability, ctx) = over(&[&root], Profile::Agents, GuideScope::Primary, true);
    assert_eq!(
        before,
        crate::tests::injected_block(&capability, &ctx).await
    );
}

/// With `all` the prompt names each source folder's root guide, by path.
#[tokio::test]
async fn the_scope_all_names_the_source_folders_guides() {
    let (_a, primary) = folder();
    let (_b, source) = folder();
    file(&primary, "AGENTS.md", "p");
    file(&source, "AGENTS.md", "s");
    let (capability, ctx) = over(&[&primary, &source], Profile::Agents, GuideScope::All, true);
    let block = crate::tests::injected_block(&capability, &ctx).await;
    assert!(block.contains("- Project guide: `AGENTS.md`"), "{block}");
    assert!(
        block.contains(&format!(
            "- Guide of the source folder {}: `{}`",
            slash_spelled(&source),
            slash_spelled(&source.join("AGENTS.md"))
        )),
        "{block}"
    );
    let (capability, ctx) = over(
        &[&primary, &source],
        Profile::Agents,
        GuideScope::Primary,
        true,
    );
    let block = crate::tests::injected_block(&capability, &ctx).await;
    assert!(!block.contains("Guide of the source folder"), "{block}");
}

/// With `all`, reading a source folder's guide says what folder it is for.
#[tokio::test]
async fn reading_a_source_folders_guide_carries_a_scope_line() {
    let (_a, primary) = folder();
    let (_b, source) = folder();
    file(&primary, "AGENTS.md", "p");
    file(&source, "AGENTS.md", "s");
    let guide = source.join("AGENTS.md").display().to_string();
    let result =
        |capability: &WorkspaceContextCapability, ctx: &CapabilityContext, path: String| {
            let (capability, ctx) = (capability.clone(), ctx.clone());
            async move {
                let mut out = OK.to_string();
                capability
                    .after_tool(&ctx, "read", &json!({ "path": path }), &mut out)
                    .await;
                out
            }
        };
    let (capability, ctx) = over(&[&primary, &source], Profile::Agents, GuideScope::All, true);
    let out = result(&capability, &ctx, guide.clone()).await;
    let value: Value = serde_json::from_str(&out).unwrap();
    let note = value["note"].as_str().expect("a note");
    assert!(note.contains("this guide is for the folder"), "{note}");
    assert!(note.contains(&slash_spelled(&source)), "{note}");
    // The primary's own guide, and the primary scope, carry none.
    let out = result(&capability, &ctx, "AGENTS.md".to_string()).await;
    assert_eq!(out, OK);
    let (capability, ctx) = over(
        &[&primary, &source],
        Profile::Agents,
        GuideScope::Primary,
        true,
    );
    assert_eq!(result(&capability, &ctx, guide).await, OK);
}

/// `/status` has a `guide` row naming the root guides, and `none` without.
#[tokio::test]
async fn status_has_a_guide_row() {
    let (_a, primary) = folder();
    let (_b, source) = folder();
    let row = |capability: &WorkspaceContextCapability, ctx: &CapabilityContext| {
        capability
            .status_rows(ctx)
            .into_iter()
            .find(|row| row.field == "guide")
            .map(|row| row.value)
    };
    let (capability, ctx) = over(&[&primary], Profile::Agents, GuideScope::Primary, true);
    assert_eq!(row(&capability, &ctx).as_deref(), Some("none"));
    file(&primary, "AGENTS.md", "p");
    file(&source, "AGENTS.md", "s");
    let (capability, ctx) = over(&[&primary], Profile::Agents, GuideScope::Primary, true);
    assert_eq!(row(&capability, &ctx).as_deref(), Some("AGENTS.md"));
    let (capability, ctx) = over(
        &[&primary, &source],
        Profile::Agents,
        GuideScope::Primary,
        true,
    );
    assert_eq!(
        row(&capability, &ctx).as_deref(),
        Some("AGENTS.md (sources' guides off)")
    );
    let (capability, ctx) = over(&[&primary, &source], Profile::Agents, GuideScope::All, true);
    let all = row(&capability, &ctx).unwrap();
    assert!(
        all.starts_with("AGENTS.md, ") && all.contains(&slash_spelled(&source)),
        "{all}"
    );
}

/// A session that is off holds nothing and reads nothing as a guide.
#[tokio::test]
async fn off_holds_no_nested_guide() {
    let (_dir, root) = folder();
    file(&root, "AGENTS.md", "root");
    file(&root, "web/AGENTS.md", "web");
    let (capability, ctx) = over(&[&root], Profile::Off, GuideScope::Primary, true);
    assert!(proceeds(&write(&capability, &ctx, "web/a.ts").await));
}

/// The fallback is off for `false`, `0` and the words `no` and `off` in any
/// case, and on for everything else, an unset value included.
#[test]
fn the_fallback_setting_reads_every_spelling_of_off() {
    let with = |value: Value| {
        let mut cfg = config::Config::default();
        cfg.set_capability_config_value("workspace-context", "guide_fallback", value);
        crate::guide_fallback(&cfg)
    };
    assert!(crate::guide_fallback(&config::Config::default()));
    for off in [
        json!(false),
        json!("false"),
        json!("No"),
        json!(" OFF "),
        json!("0"),
        json!(0),
    ] {
        assert!(!with(off.clone()), "{off}");
    }
    for on in [
        json!(true),
        json!("true"),
        json!("yes"),
        json!(1),
        json!("maybe"),
        json!(null),
    ] {
        assert!(with(on.clone()), "{on}");
    }
}
