//! Skill folders as the user manages them: spelling, refusals, bases, conventions, settings.

use super::*;

fn spelled(home: Option<&Path>, text: &str) -> String {
    FolderPath::parse_in(home, text).unwrap().to_string()
}

#[test]
fn a_typed_folder_is_spelled_one_way() {
    let home = Path::new("/home/me");
    for (typed, canonical, kind) in [
        ("~/.claude/skills", "~/.claude/skills", SkillRoot::Global),
        ("~/.claude/skills/", "~/.claude/skills", SkillRoot::Global),
        ("  ~/a//b/  ", "~/a/b", SkillRoot::Global),
        (
            "/home/me/.codex/skills/",
            "~/.codex/skills",
            SkillRoot::Global,
        ),
        ("/srv/skills", "/srv/skills", SkillRoot::Global),
        ("/srv/skills/", "/srv/skills", SkillRoot::Global),
        (".claude/skills", ".claude/skills", SkillRoot::Project),
        ("./.claude/skills/", ".claude/skills", SkillRoot::Project),
        ("tools/ai/skills", "tools/ai/skills", SkillRoot::Project),
        (" docs ", "docs", SkillRoot::Project),
    ] {
        let parsed = FolderPath::parse_in(Some(home), typed).unwrap();
        assert_eq!(parsed.spelled(), canonical, "{typed}");
        assert_eq!(parsed.kind(), kind, "{typed}");
    }
    assert_eq!(
        spelled(None, "/home/me/x"),
        "/home/me/x",
        "no home to spell from"
    );
}

#[test]
fn a_text_that_names_no_usable_folder_is_refused_in_words() {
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
        "/a/../b",
        "/home/me",
        "/home/me/",
        ".",
    ] {
        let error = FolderPath::parse_in(Some(Path::new("/home/me")), typed)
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
    let home = Path::new("/home/me");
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
        at("/var/folders/x/skills"),
        Some((PathBuf::from("/var/folders/x"), PathBuf::from("skills")))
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
    assert!(!is("~/.claude") && !is(".github/skills") && !is("/x/.claude/skills"));
}

#[test]
fn the_settings_keep_the_first_entry_of_a_folder_and_skip_the_unreadable() {
    let mut cfg = Config::default();
    cfg.set_capability_config_value(
        "skills",
        "folders",
        serde_json::json!([
            {"path": "~/.claude/skills/", "on": true},
            {"path": "~/.claude/skills", "on": false},
            {"path": "../bad", "on": true},
            {"path": "tools/skills", "on": false},
            {"path": "/srv/skills", "on": true},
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
        [
            ("tools/skills".to_string(), false),
            ("/srv/skills".to_string(), true)
        ],
        "a convention's entry is a switch, not an added folder"
    );
}
