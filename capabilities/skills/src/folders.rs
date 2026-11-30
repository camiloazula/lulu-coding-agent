//! The folders skills are read from, as the user manages them: how a folder
//! is spelled (the key the config keeps it by and the label every list shows),
//! and what the config says of each.
//!
//! A folder is Global (`~/.claude/skills`, or an absolute path) or Project
//! (`.claude/skills`, relative to the workspace). One parser turns what a
//! person types into the canonical spelling, so `~/.claude/skills/` and
//! `~/.claude/skills` are one folder.

use std::fmt;
use std::path::{Component, Path, PathBuf};

use config::{Config, Profile};

use crate::config_access::SkillsConfigExt as _;
use crate::skill::SkillRoot;

/// What a person is told when a typed folder cannot be one.
const SPELLING_WORDS: &str = "write a folder for every project as ~/… or an absolute path, \
     or a folder inside the workspace such as .claude/skills; `..` is not allowed";

/// What a person is told when a typed folder is the home directory itself.
const HOME_ITSELF: &str =
    "~ is the home directory itself; name a folder in it, such as ~/.claude/skills.";

/// A skills folder, spelled canonically.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderPath {
    kind: SkillRoot,
    spelled: String,
}

impl FolderPath {
    /// Read what a person typed as a folder: surrounding space, a trailing `/`
    /// and a leading `./` are dropped; `~`, `~/x` and an absolute path are
    /// Global, anything else is a Project folder and must stay inside the
    /// workspace.
    ///
    /// # Errors
    ///
    /// The text names no folder, the home directory or the root itself, or a
    /// path that leaves its base (`..`); in words to show.
    pub fn parse(text: &str) -> Result<Self, String> {
        Self::parse_in(std::env::home_dir().as_deref(), text)
    }

    /// [`Self::parse`] with `home` as the home directory, which an absolute
    /// path under it is spelled from.
    pub(crate) fn parse_in(home: Option<&Path>, text: &str) -> Result<Self, String> {
        let mut rest = text.trim();
        while let Some(next) = rest.strip_prefix("./") {
            rest = next;
        }
        if !rest.is_empty() && rest.chars().all(|char| char == '/') {
            return Err("The root folder is not a skills folder; name a folder in it.".to_string());
        }
        let rest = rest.trim_end_matches('/');
        if rest.is_empty() {
            return Err("Name a folder to read skills from.".to_string());
        }
        let not_a_folder =
            || format!("{rest} is not a folder skills can be read from: {SPELLING_WORDS}.");
        if rest == "~" {
            return Err(HOME_ITSELF.to_string());
        }
        if let Some(inner) = rest.strip_prefix("~/") {
            let parts = normal_parts(Path::new(inner)).ok_or_else(not_a_folder)?;
            return Ok(Self {
                kind: SkillRoot::Global,
                spelled: format!("~/{}", parts.join("/")),
            });
        }
        let path = Path::new(rest);
        if path.is_absolute() {
            let mut whole = PathBuf::new();
            for component in path.components() {
                match component {
                    Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                        whole.push(component);
                    }
                    Component::CurDir | Component::ParentDir => return Err(not_a_folder()),
                }
            }
            if let Some(under) = home.and_then(|home| whole.strip_prefix(home).ok()) {
                let parts = normal_parts(under).ok_or_else(|| HOME_ITSELF.to_string())?;
                return Ok(Self {
                    kind: SkillRoot::Global,
                    spelled: format!("~/{}", parts.join("/")),
                });
            }
            return Ok(Self {
                kind: SkillRoot::Global,
                spelled: whole.display().to_string(),
            });
        }
        let parts = normal_parts(path).ok_or_else(not_a_folder)?;
        Ok(Self {
            kind: SkillRoot::Project,
            spelled: parts.join("/"),
        })
    }

    /// The canonical spelling of a convention folder `relative` to the home
    /// or the workspace: what its config entry and its row are keyed by.
    #[must_use]
    pub(crate) fn convention(kind: SkillRoot, relative: &str) -> String {
        match kind {
            SkillRoot::Global => format!("~/{relative}"),
            SkillRoot::Project => relative.to_string(),
        }
    }

    /// Whether it is read in every project (Global) or in each workspace.
    #[must_use]
    pub const fn kind(&self) -> SkillRoot {
        self.kind
    }

    /// The canonical spelling: the config key and the label.
    #[must_use]
    pub fn spelled(&self) -> &str {
        &self.spelled
    }

    /// Whether it is one of the conventions' folders, whichever profile reads
    /// it.
    pub(crate) fn is_convention(&self) -> bool {
        Profile::ALL.into_iter().any(|profile| {
            profile
                .skill_roots()
                .iter()
                .any(|relative| Self::convention(self.kind, relative) == self.spelled)
        })
    }

    /// The folder as a base and a path below it, the pair the no-follow
    /// traversal takes: the home and what is under it, the workspace and the
    /// folder, or for an absolute folder outside the home its parent and its
    /// last component (never `/` as a base: `/var` and `/tmp` are links on
    /// macOS, and the traversal refuses a link). `None` when the base is not
    /// known: no home, or no workspace.
    pub(crate) fn locate(
        &self,
        home: Option<&Path>,
        workspace: Option<&Path>,
    ) -> Option<(PathBuf, PathBuf)> {
        match self.kind {
            SkillRoot::Project => {
                workspace.map(|workspace| (workspace.to_path_buf(), PathBuf::from(&self.spelled)))
            }
            SkillRoot::Global => {
                if let Some(under) = self.spelled.strip_prefix("~/") {
                    return home.map(|home| (home.to_path_buf(), PathBuf::from(under)));
                }
                let path = Path::new(&self.spelled);
                Some((
                    path.parent()?.to_path_buf(),
                    PathBuf::from(path.file_name()?),
                ))
            }
        }
    }
}

impl fmt::Display for FolderPath {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.spelled)
    }
}

/// The names of `path`'s components, when every one is a plain name and there
/// is at least one.
fn normal_parts(path: &Path) -> Option<Vec<String>> {
    let parts: Option<Vec<String>> = path
        .components()
        .map(|component| match component {
            Component::Normal(name) => name.to_str().map(str::to_string),
            _ => None,
        })
        .collect();
    parts.filter(|parts| !parts.is_empty())
}

/// Whether two spellings are one folder (`~/x/` and `~/x`); two that are no
/// folder are one only when they are equal.
pub(crate) fn same_folder(left: &str, right: &str) -> bool {
    match (FolderPath::parse(left), FolderPath::parse(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

/// What the config says of the skills folders, read once: the user's switch
/// of a convention folder and the folders they added, each once, in config
/// order.
#[derive(Debug, Default)]
pub(crate) struct FolderSettings {
    entries: Vec<(FolderPath, bool)>,
}

impl FolderSettings {
    /// The entries of `cfg`'s `folders`, an unreadable one skipped and a
    /// folder named twice counted once, as its first entry says.
    pub(crate) fn read(home: Option<&Path>, cfg: &Config) -> Self {
        let mut entries: Vec<(FolderPath, bool)> = Vec::new();
        for setting in cfg.skills_folders() {
            match FolderPath::parse_in(home, &setting.path) {
                Ok(path) if entries.iter().all(|(held, _)| *held != path) => {
                    entries.push((path, setting.on));
                }
                Ok(_) => {}
                Err(error) => tracing::warn!(
                    folder = %setting.path,
                    error = %error,
                    "ignoring a skills folder setting"
                ),
            }
        }
        Self { entries }
    }

    /// What the user chose for the folder `key` of `kind`; `None` when they
    /// chose nothing.
    pub(crate) fn chosen(&self, kind: SkillRoot, key: &str) -> Option<bool> {
        self.entries
            .iter()
            .find(|(path, _)| path.kind == kind && path.spelled == key)
            .map(|(_, on)| *on)
    }

    /// The folders of `kind` the user added (those that are no convention's),
    /// with whether each is on.
    pub(crate) fn added(&self, kind: SkillRoot) -> impl Iterator<Item = &(FolderPath, bool)> {
        self.entries
            .iter()
            .filter(move |(path, _)| path.kind == kind && !path.is_convention())
    }
}

#[cfg(test)]
mod tests {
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
            let error = FolderPath::parse_in(Some(Path::new("/home/me")), typed).unwrap_err();
            assert!(
                error.ends_with('.') && !error.contains("{}"),
                "{typed:?}: {error}"
            );
        }
        let error = FolderPath::parse("../x").unwrap_err();
        assert!(error.contains("`..` is not allowed"), "{error}");
        assert!(FolderPath::parse("~")
            .unwrap_err()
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
}
