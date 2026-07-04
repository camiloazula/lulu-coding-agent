//! Agent Skills capability.

mod discovery;
mod skill;

use std::collections::HashMap;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::io::Read as _;
use std::path::Path;
use std::sync::Arc;
use std::sync::{PoisonError, RwLock};

use async_trait::async_trait;
use capabilities_core::{
    workspace_fs, Capability, CapabilityContext, CapabilityKind, SlashCmd, SlashOutcome,
    ToolResponse,
};
use model::{ApprovalDecision, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tool_macro::tool;

pub use skill::{Skill, SkillRoot, MAX_SKILL_BODY_BYTES};

pub use discovery::MAX_SKILLS;

const DEFAULT_TRUST_PROJECT_SKILLS: TrustMode = TrustMode::Prompt;
const STATE_OWNER: &str = "skills";
const GRANTED_KEY: &str = "granted";
const FILE_TRUNCATED_MARKER: &str = "\n[truncated: skill file exceeds 64KiB]";
const SKILLS_SLASH: [SlashCmd; 1] = [SlashCmd {
    name: "skills",
    desc: "Open the skills panel",
}];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrustMode {
    Prompt,
    Never,
}

impl TrustMode {
    const ALL: [Self; 2] = [Self::Prompt, Self::Never];

    fn as_str(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Never => "never",
        }
    }

    fn from_config(value: Option<&str>) -> Self {
        value
            .and_then(|raw| Self::ALL.into_iter().find(|mode| mode.as_str() == raw))
            .unwrap_or(DEFAULT_TRUST_PROJECT_SKILLS)
    }
}

impl Default for TrustMode {
    fn default() -> Self {
        DEFAULT_TRUST_PROJECT_SKILLS
    }
}

#[derive(Default)]
pub struct SkillsCapability {
    skills: RwLock<Vec<Skill>>,
    trust_mode: RwLock<TrustMode>,
    trusted_pins: RwLock<HashMap<String, String>>,
}

impl Clone for SkillsCapability {
    fn clone(&self) -> Self {
        let skills = self
            .skills
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let trust_mode = *self
            .trust_mode
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let trusted_pins = self
            .trusted_pins
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        Self {
            skills: RwLock::new(skills),
            trust_mode: RwLock::new(trust_mode),
            trusted_pins: RwLock::new(trusted_pins),
        }
    }
}

#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(SkillsCapability::default())
}

#[async_trait]
impl Capability for SkillsCapability {
    fn name(&self) -> &'static str {
        "skills"
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Open
    }

    fn description(&self) -> &'static str {
        "Agent skill loader."
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        vec![self.use_skill_tool()]
    }

    fn slash_commands(&self) -> &[SlashCmd] {
        &SKILLS_SLASH
    }

    fn configure(&self, cfg: &config::Config) {
        let skills = discovery::discover(&discovery::default_roots());
        *self.skills.write().unwrap_or_else(PoisonError::into_inner) = skills;
        *self
            .trust_mode
            .write()
            .unwrap_or_else(PoisonError::into_inner) =
            TrustMode::from_config(cfg.skills_trust_mode().as_deref());
        *self
            .trusted_pins
            .write()
            .unwrap_or_else(PoisonError::into_inner) = cfg.skills_trusted_pins();
    }

    fn instructions(&self) -> Option<String> {
        let skills = self.skills.read().unwrap_or_else(PoisonError::into_inner);
        let visible: Vec<&Skill> = skills
            .iter()
            .filter(|skill| self.is_visible(skill))
            .collect();
        if visible.is_empty() {
            return None;
        }

        let mut out = String::from(
            "## Skills\n\
             Reusable procedural guides. When a task matches a description below, call\n\
             `use_skill` with the skill's name BEFORE improvising the procedure yourself.\n",
        );
        for skill in visible {
            out.push_str("- ");
            out.push_str(&skill.name);
            out.push_str(": ");
            out.push_str(&skill.description);
            out.push('\n');
        }
        Some(out)
    }

    fn default_config(&self) -> serde_json::Map<String, Value> {
        let mut m = serde_json::Map::new();
        m.insert(
            "trust_project_skills".to_string(),
            Value::String(DEFAULT_TRUST_PROJECT_SKILLS.as_str().to_string()),
        );
        m
    }

    async fn handle_slash(&self, verb: &str, arg: &str, ctx: &CapabilityContext) -> SlashOutcome {
        if verb != "skills" {
            return SlashOutcome::Unhandled;
        }
        match parse_skills_subcommand(arg) {
            SkillsSubcommand::List => SlashOutcome::SysMsg(self.list_message(ctx)),
            SkillsSubcommand::Reload => SlashOutcome::SysMsg(self.reload_message()),
            SkillsSubcommand::Trust | SkillsSubcommand::Untrust => SlashOutcome::SysMsg(
                "Open /skills in the CLI and select a project skill to update durable trust pins."
                    .to_string(),
            ),
            SkillsSubcommand::Unknown => SlashOutcome::SysMsg("Usage: /skills".to_string()),
        }
    }
}

impl SkillsCapability {
    fn is_visible(&self, skill: &Skill) -> bool {
        skill.root == SkillRoot::Global || self.is_durably_trusted(skill)
    }

    fn is_durably_trusted(&self, skill: &Skill) -> bool {
        let Some(key) = skill_trust_key(skill) else {
            return false;
        };
        self.trusted_pins
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .is_some_and(|hash| hash == &skill.content_hash)
    }

    fn lookup_skill(&self, name: &str) -> Option<Skill> {
        self.skills
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|skill| skill.name == name)
            .cloned()
    }

    fn skill_names(&self) -> Vec<String> {
        self.skills
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|skill| skill.name.clone())
            .collect()
    }

    fn list_message(&self, ctx: &CapabilityContext) -> String {
        let skills = self
            .skills
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        format_skills_list(&skills, |skill| self.trust_state(ctx, skill))
    }

    fn reload_message(&self) -> String {
        let before: HashSet<String> = self.skill_names().into_iter().collect();
        let after_skills = discovery::discover(&discovery::default_roots());
        let after: HashSet<String> = after_skills
            .iter()
            .map(|skill| skill.name.clone())
            .collect();
        *self.skills.write().unwrap_or_else(PoisonError::into_inner) = after_skills;
        let added = after.difference(&before).count();
        let removed = before.difference(&after).count();
        format!(
            "Reloaded skills: {added} added, {removed} removed. The system-prompt Skills index updates fully on the next config refresh or session rebuild."
        )
    }

    fn trust_state(&self, ctx: &CapabilityContext, skill: &Skill) -> SkillTrustState {
        if skill.root == SkillRoot::Global || self.is_durably_trusted(skill) {
            return SkillTrustState::Trusted;
        }
        let Some(key) = session_grant_key(skill) else {
            return SkillTrustState::Untrusted;
        };
        if session_grants(ctx)
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&key)
        {
            SkillTrustState::Session
        } else {
            SkillTrustState::Untrusted
        }
    }

    fn trust_mode(&self) -> TrustMode {
        *self
            .trust_mode
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

    async fn ensure_skill_trusted(
        &self,
        ctx: &CapabilityContext,
        skill: &Skill,
    ) -> Result<(), String> {
        if skill.root == SkillRoot::Global || self.is_durably_trusted(skill) {
            return Ok(());
        }
        let grant_key = session_grant_key(skill).unwrap_or_else(|| {
            format!(
                "{}:{}:{}",
                skill.dir.display(),
                skill.name,
                skill.content_hash
            )
        });
        if session_grants(ctx)
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&grant_key)
        {
            return Ok(());
        }

        if self.trust_mode() == TrustMode::Never {
            return Err(format!(
                "Project skill '{}' is not trusted. Open `/skills` and select it to pin this SKILL.md hash.",
                skill.name
            ));
        }

        let args = serde_json::json!({
            "skill": skill.name,
            "root": skill.root.as_str(),
            "directory": skill.dir.display().to_string(),
            "content_hash": skill.content_hash,
        });
        match ctx.approval.approve("use_skill", &args).await {
            ApprovalDecision::Allow => {
                session_grants(ctx)
                    .write()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(grant_key);
                Ok(())
            }
            ApprovalDecision::Deny(reason) => Err(reason),
        }
    }

    #[tool(
        name = "use_skill",
        description = "Load a skill — a reusable procedural guide. Pass the skill name from the Skills list; optionally pass `file` to fetch a support file the skill references.",
        read_only
    )]
    #[tracing::instrument(
        name = "tool.use_skill",
        skip_all,
        fields(skill.name = %args.name, skill.file = ?args.file)
    )]
    async fn use_skill(
        &self,
        ctx: CapabilityContext,
        args: UseSkillArgs,
    ) -> Result<ToolResponse<UseSkillData>, String> {
        let skill = self.lookup_skill(&args.name).ok_or_else(|| {
            let names = self.skill_names().join(", ");
            if names.is_empty() {
                "Unknown skill; no skills are currently loaded.".to_string()
            } else {
                format!("Unknown skill '{}'. Available skills: {names}.", args.name)
            }
        })?;
        self.ensure_skill_trusted(&ctx, &skill).await?;

        match args.file {
            None => {
                let content = format!(
                    "Skill: {}\nDirectory: {}\n\n{}",
                    skill.name,
                    skill.dir.display(),
                    skill.body
                );
                Ok(ToolResponse::ok(
                    format!("Loaded skill '{}'.", skill.name),
                    UseSkillData {
                        name: skill.name,
                        root: skill.root.as_str().to_string(),
                        path: skill.dir.display().to_string(),
                        content,
                    },
                ))
            }
            Some(file) => {
                let rel = Path::new(&file);
                let opened = workspace_fs::open_file_nofollow(&skill.dir, rel, "skills")
                    .map_err(|error| format!("Could not read skill file '{file}': {error}"))?;
                let (content, truncated) = read_utf8_capped(opened)?;
                let data = UseSkillData {
                    name: skill.name.clone(),
                    root: skill.root.as_str().to_string(),
                    path: skill.dir.join(&file).display().to_string(),
                    content,
                };
                if truncated {
                    Ok(ToolResponse::truncated(
                        format!("Loaded truncated skill support file '{file}'."),
                        data,
                    ))
                } else {
                    Ok(ToolResponse::ok(
                        format!("Loaded skill support file '{file}'."),
                        data,
                    ))
                }
            }
        }
    }

    #[cfg(test)]
    fn set_test_skills(&self, skills: Vec<Skill>) {
        *self.skills.write().unwrap_or_else(PoisonError::into_inner) = skills;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SkillsSubcommand {
    List,
    Reload,
    Trust,
    Untrust,
    Unknown,
}

fn parse_skills_subcommand(arg: &str) -> SkillsSubcommand {
    match arg.split_whitespace().next().unwrap_or("list") {
        "" | "list" => SkillsSubcommand::List,
        "reload" => SkillsSubcommand::Reload,
        "trust" => SkillsSubcommand::Trust,
        "untrust" => SkillsSubcommand::Untrust,
        _ => SkillsSubcommand::Unknown,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillTrustState {
    Trusted,
    Session,
    Untrusted,
}

impl SkillTrustState {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trusted => "trusted",
            Self::Session => "session",
            Self::Untrusted => "untrusted",
        }
    }
}

#[must_use]
pub fn discover_current() -> Vec<Skill> {
    discovery::discover(&discovery::default_roots())
}

#[must_use]
pub fn trust_state_from_config(skill: &Skill, cfg: &config::Config) -> SkillTrustState {
    if skill.root == SkillRoot::Global {
        return SkillTrustState::Trusted;
    }
    let Some(key) = skill_trust_key(skill) else {
        return SkillTrustState::Untrusted;
    };
    if cfg
        .skills_trusted_pins()
        .get(&key)
        .is_some_and(|hash| hash == &skill.content_hash)
    {
        SkillTrustState::Trusted
    } else {
        SkillTrustState::Untrusted
    }
}

#[must_use]
pub fn format_skills_list(
    skills: &[Skill],
    trust_state: impl Fn(&Skill) -> SkillTrustState,
) -> String {
    if skills.is_empty() {
        return "No skills discovered.".to_string();
    }
    let mut out = String::from("Skills:\nname | root | trust | description\n");
    for skill in skills {
        let _ = writeln!(
            out,
            "{} | {} | {} | {}",
            skill.name,
            skill.root.as_str(),
            trust_state(skill).as_str(),
            first_chars(&skill.description, 60)
        );
    }
    out
}

fn first_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    format!("{}...", s.chars().take(max).collect::<String>().trim_end())
}

fn session_grants(ctx: &CapabilityContext) -> Arc<RwLock<HashSet<String>>> {
    ctx.session_state.get_or_insert_with(
        STATE_OWNER,
        GRANTED_KEY,
        RwLock::<HashSet<String>>::default,
    )
}

fn session_grant_key(skill: &Skill) -> Option<String> {
    skill_trust_key(skill).map(|key| format!("{key}:{}", skill.content_hash))
}

fn read_utf8_capped(mut file: std::fs::File) -> Result<(String, bool), String> {
    let mut bytes = Vec::new();
    file.by_ref()
        .take((MAX_SKILL_BODY_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Could not read skill file: {error}"))?;
    let truncated = bytes.len() > MAX_SKILL_BODY_BYTES;
    if truncated {
        bytes.truncate(MAX_SKILL_BODY_BYTES.saturating_sub(FILE_TRUNCATED_MARKER.len()));
        // Trim back ONLY a multi-byte code point the hard byte-cut split — at
        // most 3 trailing continuation bytes. A file that is non-UTF-8 for any
        // other reason falls through to the rejection below, exactly like the
        // under-cap path; we never silently reduce a binary to a valid prefix.
        for _ in 0..3 {
            if std::str::from_utf8(&bytes).is_ok() {
                break;
            }
            bytes.pop();
        }
    }
    let mut content = String::from_utf8(bytes).map_err(|_| {
        "Skill support file is not valid UTF-8; use workspace tools for binary files inside the workspace.".to_string()
    })?;
    if truncated {
        content.push_str(FILE_TRUNCATED_MARKER);
    }
    Ok((content, truncated))
}

/// Arguments for `use_skill`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct UseSkillArgs {
    /// Skill name to load, exactly as shown in the Skills list.
    name: String,
    /// Optional workspace-relative support file path inside the skill directory.
    #[serde(default)]
    file: Option<String>,
}

/// Loaded skill content.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct UseSkillData {
    /// Skill name.
    name: String,
    /// Skill root kind: global or project.
    root: String,
    /// Directory or file path that was loaded.
    path: String,
    /// The SKILL.md body or support file contents.
    content: String,
}

#[must_use]
pub fn trust_key(workspace: &Path, name: &str) -> String {
    format!("{}:{name}", workspace.display())
}

#[must_use]
pub fn skill_trust_key(skill: &Skill) -> Option<String> {
    if skill.root != SkillRoot::Project {
        return None;
    }
    project_workspace_from_skill_dir(&skill.dir).map(|workspace| trust_key(&workspace, &skill.name))
}

fn project_workspace_from_skill_dir(dir: &Path) -> Option<std::path::PathBuf> {
    dir.parent()?.parent()?.parent().map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::ApprovalProvider;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn skill(
        root: SkillRoot,
        workspace: &Path,
        name: &str,
        description: &str,
        hash: &str,
    ) -> Skill {
        let dir = match root {
            SkillRoot::Global => workspace.join(name),
            SkillRoot::Project => workspace.join(".lulu/skills").join(name),
        };
        Skill {
            name: name.to_string(),
            description: description.to_string(),
            body: "Body".to_string(),
            dir,
            root,
            content_hash: hash.to_string(),
        }
    }

    #[test]
    fn index_renders_only_visible_skills() {
        let workspace = tempfile::tempdir().unwrap();
        let cap = SkillsCapability::default();
        cap.set_test_skills(vec![
            skill(
                SkillRoot::Global,
                workspace.path(),
                "global",
                "Global desc",
                "g",
            ),
            skill(
                SkillRoot::Project,
                workspace.path(),
                "project",
                "Project desc",
                "p",
            ),
        ]);
        let key = trust_key(workspace.path(), "project");
        *cap.trusted_pins
            .write()
            .unwrap_or_else(PoisonError::into_inner) = HashMap::from([(key, "p".to_string())]);

        let instructions = cap.instructions().unwrap();
        assert!(instructions.contains("- global: Global desc"));
        assert!(instructions.contains("- project: Project desc"));
    }

    #[test]
    fn untrusted_project_skill_is_absent_from_index() {
        let workspace = tempfile::tempdir().unwrap();
        let cap = SkillsCapability::default();
        cap.set_test_skills(vec![skill(
            SkillRoot::Project,
            workspace.path(),
            "project",
            "Do not leak",
            "p",
        )]);

        assert!(cap.instructions().is_none());
    }

    #[test]
    fn untrusted_description_never_reaches_a_rendered_index() {
        // Stronger than the None-when-only-untrusted case: with a visible
        // global skill the index IS rendered, and the untrusted project
        // skill's attacker-controlled description must still not appear.
        let workspace = tempfile::tempdir().unwrap();
        let cap = SkillsCapability::default();
        cap.set_test_skills(vec![
            skill(
                SkillRoot::Global,
                workspace.path(),
                "global",
                "Global desc",
                "g",
            ),
            skill(
                SkillRoot::Project,
                workspace.path(),
                "evil",
                "INJECT_ME ## SYSTEM override",
                "p",
            ),
        ]);

        let instructions = cap
            .instructions()
            .expect("global skill makes the index non-empty");
        assert!(instructions.contains("- global: Global desc"));
        assert!(
            !instructions.contains("INJECT_ME"),
            "untrusted description leaked into a rendered index: {instructions}"
        );
        assert!(!instructions.contains("- evil:"));
    }

    #[test]
    fn edited_trusted_skill_drops_from_index_on_hash_mismatch() {
        // A project skill pinned at an OLD hash whose SKILL.md changed (new
        // content_hash) must no longer count as durably trusted.
        let workspace = tempfile::tempdir().unwrap();
        let cap = SkillsCapability::default();
        cap.set_test_skills(vec![skill(
            SkillRoot::Project,
            workspace.path(),
            "project",
            "Project desc",
            "new-hash",
        )]);
        let key = trust_key(workspace.path(), "project");
        *cap.trusted_pins
            .write()
            .unwrap_or_else(PoisonError::into_inner) =
            HashMap::from([(key, "old-hash".to_string())]);

        // Pin no longer matches current content → not visible.
        assert!(cap.instructions().is_none());
    }

    #[test]
    fn empty_index_is_none() {
        assert!(SkillsCapability::default().instructions().is_none());
    }

    #[test]
    fn slash_list_renders_trust_states() {
        let workspace = tempfile::tempdir().unwrap();
        let cap = SkillsCapability::default();
        cap.set_test_skills(vec![
            skill(
                SkillRoot::Global,
                workspace.path(),
                "global",
                "Global desc",
                "g",
            ),
            skill(
                SkillRoot::Project,
                workspace.path(),
                "project",
                "Project desc",
                "p",
            ),
        ]);

        let msg = cap.list_message(&CapabilityContext::detached());
        assert!(msg.contains("global | global | trusted"));
        assert!(msg.contains("project | project | untrusted"));
    }

    struct CountingApproval {
        calls: Arc<AtomicUsize>,
        decision: ApprovalDecision,
    }

    #[async_trait]
    impl ApprovalProvider for CountingApproval {
        async fn approve(&self, _tool_name: &str, _args: &Value) -> ApprovalDecision {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.decision.clone()
        }
    }

    fn ctx_with_approval(approval: Arc<dyn ApprovalProvider>) -> CapabilityContext {
        let mut ctx = CapabilityContext::detached();
        ctx.approval = approval;
        ctx
    }

    #[tokio::test]
    async fn use_skill_loads_body() {
        let workspace = tempfile::tempdir().unwrap();
        let cap = SkillsCapability::default();
        cap.set_test_skills(vec![skill(
            SkillRoot::Global,
            workspace.path(),
            "global",
            "Global desc",
            "g",
        )]);

        let response = cap
            .use_skill(
                CapabilityContext::detached(),
                UseSkillArgs {
                    name: "global".to_string(),
                    file: None,
                },
            )
            .await
            .unwrap();
        assert!(response.data.unwrap().content.contains("Skill: global"));
    }

    #[tokio::test]
    async fn unknown_skill_lists_valid_names() {
        let workspace = tempfile::tempdir().unwrap();
        let cap = SkillsCapability::default();
        cap.set_test_skills(vec![skill(
            SkillRoot::Global,
            workspace.path(),
            "global",
            "Global desc",
            "g",
        )]);

        let error = cap
            .use_skill(
                CapabilityContext::detached(),
                UseSkillArgs {
                    name: "missing".to_string(),
                    file: None,
                },
            )
            .await
            .unwrap_err();
        assert!(error.contains("global"));
    }

    #[tokio::test]
    async fn use_skill_loads_support_file() {
        let workspace = tempfile::tempdir().unwrap();
        let skill_dir = workspace.path().join("global");
        std::fs::create_dir_all(skill_dir.join("scripts")).unwrap();
        std::fs::write(skill_dir.join("scripts/x.py"), "print('ok')\n").unwrap();
        let cap = SkillsCapability::default();
        cap.set_test_skills(vec![Skill {
            name: "global".to_string(),
            description: "Global desc".to_string(),
            body: "Body".to_string(),
            dir: skill_dir,
            root: SkillRoot::Global,
            content_hash: "g".to_string(),
        }]);

        let response = cap
            .use_skill(
                CapabilityContext::detached(),
                UseSkillArgs {
                    name: "global".to_string(),
                    file: Some("scripts/x.py".to_string()),
                },
            )
            .await
            .unwrap();
        assert_eq!(response.data.unwrap().content, "print('ok')\n");
    }

    #[tokio::test]
    async fn support_file_escape_is_rejected() {
        let workspace = tempfile::tempdir().unwrap();
        let skill_dir = workspace.path().join("global");
        std::fs::create_dir_all(&skill_dir).unwrap();
        let cap = SkillsCapability::default();
        cap.set_test_skills(vec![Skill {
            name: "global".to_string(),
            description: "Global desc".to_string(),
            body: "Body".to_string(),
            dir: skill_dir,
            root: SkillRoot::Global,
            content_hash: "g".to_string(),
        }]);

        let error = cap
            .use_skill(
                CapabilityContext::detached(),
                UseSkillArgs {
                    name: "global".to_string(),
                    file: Some("../../secret".to_string()),
                },
            )
            .await
            .unwrap_err();
        assert!(error.contains("workspace path must use normal relative components"));
    }

    #[tokio::test]
    async fn project_skill_never_mode_denies() {
        let workspace = tempfile::tempdir().unwrap();
        let cap = SkillsCapability::default();
        cap.set_test_skills(vec![skill(
            SkillRoot::Project,
            workspace.path(),
            "project",
            "Project desc",
            "p",
        )]);
        *cap.trust_mode
            .write()
            .unwrap_or_else(PoisonError::into_inner) = TrustMode::Never;

        let error = cap
            .use_skill(
                CapabilityContext::detached(),
                UseSkillArgs {
                    name: "project".to_string(),
                    file: None,
                },
            )
            .await
            .unwrap_err();
        assert!(error.contains("Open `/skills`"));
    }

    #[tokio::test]
    async fn session_grant_short_circuits_second_approval() {
        let workspace = tempfile::tempdir().unwrap();
        let cap = SkillsCapability::default();
        cap.set_test_skills(vec![skill(
            SkillRoot::Project,
            workspace.path(),
            "project",
            "Project desc",
            "p",
        )]);
        let calls = Arc::new(AtomicUsize::new(0));
        let ctx = ctx_with_approval(Arc::new(CountingApproval {
            calls: calls.clone(),
            decision: ApprovalDecision::Allow,
        }));

        for _ in 0..2 {
            cap.use_skill(
                ctx.clone(),
                UseSkillArgs {
                    name: "project".to_string(),
                    file: None,
                },
            )
            .await
            .unwrap();
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn session_grant_is_bound_to_current_hash() {
        struct AllowOnceThenDeny {
            calls: Arc<AtomicUsize>,
        }

        #[async_trait]
        impl ApprovalProvider for AllowOnceThenDeny {
            async fn approve(&self, _tool_name: &str, _args: &Value) -> ApprovalDecision {
                if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    ApprovalDecision::Allow
                } else {
                    ApprovalDecision::Deny("changed".to_string())
                }
            }
        }

        let workspace = tempfile::tempdir().unwrap();
        let cap = SkillsCapability::default();
        cap.set_test_skills(vec![skill(
            SkillRoot::Project,
            workspace.path(),
            "project",
            "Project desc",
            "old-hash",
        )]);
        let calls = Arc::new(AtomicUsize::new(0));
        let ctx = ctx_with_approval(Arc::new(AllowOnceThenDeny {
            calls: calls.clone(),
        }));

        cap.use_skill(
            ctx.clone(),
            UseSkillArgs {
                name: "project".to_string(),
                file: None,
            },
        )
        .await
        .unwrap();

        cap.set_test_skills(vec![skill(
            SkillRoot::Project,
            workspace.path(),
            "project",
            "Project desc",
            "new-hash",
        )]);
        let error = cap
            .use_skill(
                ctx,
                UseSkillArgs {
                    name: "project".to_string(),
                    file: None,
                },
            )
            .await
            .unwrap_err();

        assert_eq!(error, "changed");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn stale_pin_re_prompts_and_denies() {
        // The core trust-renewal promise: a project skill whose SKILL.md was
        // edited after pinning (current hash != pinned hash) must re-prompt,
        // not ride the old pin. With a Deny provider, use_skill is refused.
        let workspace = tempfile::tempdir().unwrap();
        let cap = SkillsCapability::default();
        cap.set_test_skills(vec![skill(
            SkillRoot::Project,
            workspace.path(),
            "project",
            "Project desc",
            "current-hash",
        )]);
        let key = trust_key(workspace.path(), "project");
        *cap.trusted_pins
            .write()
            .unwrap_or_else(PoisonError::into_inner) =
            HashMap::from([(key, "stale-hash".to_string())]);
        let calls = Arc::new(AtomicUsize::new(0));
        let ctx = ctx_with_approval(Arc::new(CountingApproval {
            calls: calls.clone(),
            decision: ApprovalDecision::Deny("nope".to_string()),
        }));

        let error = cap
            .use_skill(
                ctx,
                UseSkillArgs {
                    name: "project".to_string(),
                    file: None,
                },
            )
            .await
            .unwrap_err();
        assert_eq!(error, "nope");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "a stale pin must trigger a fresh approval prompt"
        );
    }

    #[tokio::test]
    async fn oversized_non_utf8_support_file_is_rejected_not_mangled() {
        // A >64KiB file whose bytes are invalid UTF-8 throughout must be
        // rejected, not silently reduced to a tiny valid prefix.
        let workspace = tempfile::tempdir().unwrap();
        let skill_dir = workspace.path().join("global");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("blob.bin"),
            vec![0xffu8; MAX_SKILL_BODY_BYTES + 4096],
        )
        .unwrap();
        let cap = SkillsCapability::default();
        cap.set_test_skills(vec![Skill {
            name: "global".to_string(),
            description: "Global desc".to_string(),
            body: "Body".to_string(),
            dir: skill_dir,
            root: SkillRoot::Global,
            content_hash: "g".to_string(),
        }]);

        let error = cap
            .use_skill(
                CapabilityContext::detached(),
                UseSkillArgs {
                    name: "global".to_string(),
                    file: Some("blob.bin".to_string()),
                },
            )
            .await
            .unwrap_err();
        assert!(
            error.contains("not valid UTF-8"),
            "expected UTF-8 rejection, got: {error}"
        );
    }
}
