//! Skill folders as the user manages them: spelling, refusals, bases, conventions, settings.

use super::*;
use crate::tests::absolute;

fn spelled(home: Option<&Path>, text: &str) -> String {
    FolderPath::parse_in(home, text).unwrap().to_string()
}

#[test]
fn a_typed_folder_is_spelled_one_way() {
    let me = absolute("/home/me");
    let home = Path::new(&me);
    let (under_home, outside) = (absolute("/home/me/.codex/skills/"), absolute("/srv/skills"));
    let trailing = format!("{outside}/");
    for (typed, canonical, kind) in [
        ("~/.claude/skills", "~/.claude/skills", SkillRoot::Global),
        ("~/.claude/skills/", "~/.claude/skills", SkillRoot::Global),
        ("  ~/a//b/  ", "~/a/b", SkillRoot::Global),
        (under_home.as_str(), "~/.codex/skills", SkillRoot::Global),
        (outside.as_str(), outside.as_str(), SkillRoot::Global),
        (trailing.as_str(), outside.as_str(), SkillRoot::Global),
        (".claude/skills", ".claude/skills", SkillRoot::Project),
        ("./.claude/skills/", ".claude/skills", SkillRoot::Project),
        ("tools/ai/skills", "tools/ai/skills", SkillRoot::Project),
        (" docs ", "docs", SkillRoot::Project),
    ] {
        let parsed = FolderPath::parse_in(Some(home), typed).unwrap();
        assert_eq!(parsed.spelled(), canonical, "{typed}");
        assert_eq!(parsed.kind(), kind, "{typed}");
    }
    let x = absolute("/home/me/x");
    assert_eq!(spelled(None, &x), x, "no home to spell from");
    if cfg!(windows) {
        for (typed, canonical) in [
            (r"~\.claude\skills\", "~/.claude/skills"),
            (r".\tools\ai", "tools/ai"),
            (r"C:\srv\skills", "C:/srv/skills"),
        ] {
            assert_eq!(spelled(Some(home), typed), canonical, "{typed}");
        }
    }
}

#[test]
fn a_text_that_names_no_usable_folder_is_refused_in_words() {
    let me = absolute("/home/me");
    let (itself, climbing) = (format!("{me}/"), absolute("/a/../b"));
    for typed in [
        "",
        "  ",
        "./",
        "/",
        "//",
        "~",
        "~/",
        "..",
        "../x",
        "a/../b",
        "a/./b/..",
        "~/../x",
        climbing.as_str(),
        me.as_str(),
        itself.as_str(),
        ".",
    ] {
        let error = FolderPath::parse_in(Some(Path::new(&me)), typed)
            .unwrap_err()
            .to_string();
        assert!(
            error.ends_with('.') && !error.contains("{}"),
            "{typed:?}: {error}"
        );
    }
    let error = FolderPath::parse("../x").unwrap_err().to_string();
    assert!(error.contains("`..` is not allowed"), "{error}");
    assert!(FolderPath::parse("~")
        .unwrap_err()
        .to_string()
        .contains("home directory"));
}

#[test]
fn a_folder_is_located_below_a_base_that_is_never_the_root() {
    let me = absolute("/home/me");
    let home = Path::new(&me);
    let workspace = Path::new("/work/ws");
    let at = |typed: &str| {
        FolderPath::parse_in(Some(home), typed)
            .unwrap()
            .locate(Some(home), Some(workspace))
    };
    assert_eq!(
        at("~/.claude/skills"),
        Some((home.to_path_buf(), PathBuf::from(".claude/skills")))
    );
    assert_eq!(
        at(&absolute("/var/folders/x/skills")),
        Some((
            PathBuf::from(absolute("/var/folders/x")),
            PathBuf::from("skills")
        ))
    );
    assert_eq!(
        at("a/b/c"),
        Some((workspace.to_path_buf(), PathBuf::from("a/b/c")))
    );
    let project = FolderPath::parse_in(Some(home), "a").unwrap();
    assert_eq!(project.locate(Some(home), None), None, "no workspace");
    let global = FolderPath::parse_in(Some(home), "~/a").unwrap();
    assert_eq!(global.locate(None, Some(workspace)), None, "no home");
}

#[test]
fn the_conventions_folders_are_known_by_their_spelling() {
    let is = |typed: &str| FolderPath::parse_in(None, typed).unwrap().is_convention();
    assert!(is("~/.claude/skills") && is(".claude/skills") && is("~/.agents/skills/"));
    assert!(is("~/.codex/skills") && is(".codex/skills"));
    assert!(!is("~/.claude") && !is(".github/skills"));
    assert!(!is(&absolute("/x/.claude/skills")));
}

#[test]
fn the_settings_keep_the_first_entry_of_a_folder_and_skip_the_unreadable() {
    let outside = absolute("/srv/skills");
    let mut cfg = Config::default();
    cfg.set_capability_config_value(
        "skills",
        "folders",
        serde_json::json!([
            {"path": "~/.claude/skills/", "on": true},
            {"path": "~/.claude/skills", "on": false},
            {"path": "../bad", "on": true},
            {"path": "tools/skills", "on": false},
            {"path": outside, "on": true},
        ]),
    );
    let settings = FolderSettings::read(None, &cfg);
    assert_eq!(
        settings.chosen(SkillRoot::Global, "~/.claude/skills"),
        Some(true)
    );
    assert_eq!(
        settings.chosen(SkillRoot::Project, "~/.claude/skills"),
        None
    );
    let added: Vec<(String, bool)> = settings
        .added(SkillRoot::Project)
        .map(|(path, on)| (path.to_string(), *on))
        .chain(
            settings
                .added(SkillRoot::Global)
                .map(|(path, on)| (path.to_string(), *on)),
        )
        .collect();
    assert_eq!(
        added,
        [("tools/skills".to_string(), false), (outside, true)],
        "a convention's entry is a switch, not an added folder"
    );
}
