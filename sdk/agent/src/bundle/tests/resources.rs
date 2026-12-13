//! Tests of the singleton resources a bundle collects from its capabilities:
//! which collision is reported, what each capability is bound to, and what a
//! set built without a bundle reads.

use std::path::PathBuf;

use capabilities_core::{
    ChangeEvent, ChangedFile, FileSides, PluginMcpServer, PluginMcpServers, PluginSkillRoot,
    PluginSkillRoots, Provided, RecoverPoisonedLock, RevertPlan, Shell, ToolClaim, ToolClaims,
    WorkingSet, WorkingSetError, WorkspaceDirs,
};

use super::*;

/// The nine singleton resources, in the order `build_agent` checks them.
const NINE: [&str; 9] = [
    "workspace_dirs",
    "code_intelligence",
    "history_maintainer",
    "plugin_skill_roots",
    "plugin_mcp_servers",
    "session_memory",
    "working_set",
    "shell",
    "tool_claims",
];

/// The six of them `AgentBundle::new` checks, in its order.
const SIX: [&str; 6] = [
    "workspace_dirs",
    "code_intelligence",
    "history_maintainer",
    "session_memory",
    "working_set",
    "shell",
];

struct NoCode;

#[async_trait::async_trait]
impl CodeIntelligence for NoCode {
    async fn repo_map(&self, _request: RepoMapRequest) -> Result<serde_json::Value, String> {
        Err("unused in resource tests".to_string())
    }

    async fn detect_languages(
        &self,
        _request: DetectLanguagesRequest,
    ) -> Result<serde_json::Value, String> {
        Err("unused in resource tests".to_string())
    }

    async fn ast_search(&self, _request: AstSearchRequest) -> Result<serde_json::Value, String> {
        Err("unused in resource tests".to_string())
    }
}

struct KeepHistory;

#[async_trait::async_trait]
impl HistoryMaintainer for KeepHistory {
    async fn maintain(&self, _ctx: &HistoryMaintenanceContext) -> HistoryMaintenanceOutcome {
        HistoryMaintenanceOutcome::Unchanged
    }
}

struct NoPlugins;

impl PluginSkillRoots for NoPlugins {
    fn skill_roots(&self, _cfg: &Config) -> Vec<PluginSkillRoot> {
        Vec::new()
    }
}

impl PluginMcpServers for NoPlugins {
    fn mcp_servers(&self, _cfg: &Config) -> Vec<PluginMcpServer> {
        Vec::new()
    }
}

impl ToolClaims for NoPlugins {
    fn claims(
        &self,
        _cfg: &Config,
        _workspace_dirs: &[PathBuf],
        _storage: Option<&StorageDirs>,
    ) -> Vec<ToolClaim> {
        Vec::new()
    }

    fn choose(
        &self,
        _cfg: &mut Config,
        _workspace_dirs: &[PathBuf],
        _tool: CanonicalTool,
        _plugin: Option<&str>,
    ) -> bool {
        false
    }
}

struct NoRecord;

#[async_trait::async_trait]
impl WorkingSet for NoRecord {
    async fn changes(&self, _ctx: &CapabilityContext) -> Vec<ChangedFile> {
        Vec::new()
    }

    async fn sides(
        &self,
        _ctx: &CapabilityContext,
        _path: &str,
    ) -> Result<FileSides, WorkingSetError> {
        Err(WorkingSetError::NoRecord)
    }

    async fn revert_plan(
        &self,
        _ctx: &CapabilityContext,
        _path: &str,
    ) -> Result<RevertPlan, WorkingSetError> {
        Err(WorkingSetError::NoRecord)
    }

    async fn revert(&self, _ctx: &CapabilityContext, _path: &str) -> Result<(), WorkingSetError> {
        Err(WorkingSetError::NoRecord)
    }

    async fn subscribe(
        &self,
        _ctx: &CapabilityContext,
    ) -> tokio::sync::mpsc::UnboundedReceiver<ChangeEvent> {
        tokio::sync::mpsc::unbounded_channel().1
    }
}

struct NoShell;

#[async_trait::async_trait]
impl Shell for NoShell {
    async fn run(&self, _ctx: &CapabilityContext, _command: &str, _timeout_secs: u32) -> String {
        String::new()
    }
}

/// One handle of each resource, each its own allocation.
#[derive(Clone)]
struct Handles {
    workspace_dirs: Vec<PathBuf>,
    code_intelligence: Arc<dyn CodeIntelligence>,
    history_maintainer: Arc<dyn HistoryMaintainer>,
    plugin_skill_roots: Arc<dyn PluginSkillRoots>,
    plugin_mcp_servers: Arc<dyn PluginMcpServers>,
    session_memory: Arc<dyn SessionMemory>,
    working_set: Arc<dyn WorkingSet>,
    shell: Arc<dyn Shell>,
    tool_claims: Arc<dyn ToolClaims>,
}

impl Handles {
    fn new(folder: &str) -> Self {
        Self {
            workspace_dirs: vec![PathBuf::from(folder)],
            code_intelligence: Arc::new(NoCode),
            history_maintainer: Arc::new(KeepHistory),
            plugin_skill_roots: Arc::new(NoPlugins),
            plugin_mcp_servers: Arc::new(NoPlugins),
            session_memory: Arc::new(capability_memory::FileMemory::at(
                PathBuf::from(folder).join("transcripts"),
            )),
            working_set: Arc::new(NoRecord),
            shell: Arc::new(NoShell),
            tool_claims: Arc::new(NoPlugins),
        }
    }
}

/// A capability named `name` that offers the resources named in `offers`.
struct Offers {
    name: &'static str,
    offers: Vec<&'static str>,
    handles: Handles,
}

impl Offers {
    fn arc(name: &'static str, offers: &[&'static str], handles: &Handles) -> Arc<Self> {
        Arc::new(Self {
            name,
            offers: offers.to_vec(),
            handles: handles.clone(),
        })
    }
}

impl Capability for Offers {
    fn name(&self) -> &str {
        self.name
    }

    fn provide(&self, out: &mut Provided) {
        let handles = &self.handles;
        for resource in &self.offers {
            match *resource {
                "workspace_dirs" => out.provide::<WorkspaceDirs>(handles.workspace_dirs.clone()),
                "code_intelligence" => {
                    out.provide::<dyn CodeIntelligence>(handles.code_intelligence.clone());
                }
                "history_maintainer" => {
                    out.provide::<dyn HistoryMaintainer>(handles.history_maintainer.clone());
                }
                "plugin_skill_roots" => {
                    out.provide::<dyn PluginSkillRoots>(handles.plugin_skill_roots.clone());
                }
                "plugin_mcp_servers" => {
                    out.provide::<dyn PluginMcpServers>(handles.plugin_mcp_servers.clone());
                }
                "session_memory" => {
                    out.provide::<dyn SessionMemory>(handles.session_memory.clone());
                }
                "working_set" => out.provide::<dyn WorkingSet>(handles.working_set.clone()),
                "shell" => out.provide::<dyn Shell>(handles.shell.clone()),
                "tool_claims" => out.provide::<dyn ToolClaims>(handles.tool_claims.clone()),
                other => panic!("no resource is named {other}"),
            }
        }
    }
}

/// A capability that keeps the resources it was bound to.
struct Bound(Arc<Mutex<Option<CapabilityResources>>>);

impl Capability for Bound {
    fn name(&self) -> &'static str {
        "bound"
    }

    fn bind_resources(&self, resources: &CapabilityResources) {
        *self.0.lock().recover_poisoned() = Some(resources.clone());
    }
}

/// `build_agent` over `capabilities`, registered in order.
fn build(capabilities: Vec<Arc<dyn Capability>>) -> Result<AgentBundle, BuildAgentError> {
    let registry = Arc::new(Registry::new());
    for capability in capabilities {
        capabilities_core::register_capability(&registry, move |_| capability.clone());
    }
    build_agent(BuildAgentOptions {
        model: Some("openai:test-model".parse().unwrap()),
        config: Some(Config::default()),
        registry: Some(registry),
        ..BuildAgentOptions::default()
    })
}

/// A runner over `capabilities`, built without a bundle.
fn runner_of(capabilities: Vec<Arc<dyn Capability>>) -> Arc<Runner<CapabilityContext, String>> {
    let config = Config::default();
    let model = resolve_model(&"openai:test-model".parse().unwrap(), &config);
    Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(model)
            .capabilities(capabilities)
            .build()
            .expect("test agent builds"),
    )
}

fn collision_text(resource: &str, first: &str, second: &str) -> String {
    format!(
        "singleton capability resource '{resource}' is provided by both '{first}' and \
         '{second}'; make the providers mutually exclusive with a slot"
    )
}

/// Two owners of any one of the nine resources fail the build, and the error
/// names the resource and the two owners in registration order.
#[test]
fn every_collision_names_the_resource_and_both_owners() {
    let handles = Handles::new("/offered");
    for resource in NINE {
        let error = build(vec![
            Offers::arc("first-owner", &[resource], &handles),
            Offers::arc("second-owner", &[resource], &handles),
        ])
        .err()
        .unwrap_or_else(|| panic!("two owners of {resource} must fail the build"));
        assert_eq!(
            error.to_string(),
            collision_text(resource, "first-owner", "second-owner")
        );
    }
}

/// With two collisions in one bundle, the one checked first is reported: each
/// pair of neighbours in the check order, offered in the reverse order.
#[test]
fn two_collisions_at_once_report_the_one_checked_first() {
    let handles = Handles::new("/offered");
    for pair in NINE.windows(2) {
        let (first, then) = (pair[0], pair[1]);
        let error = build(vec![
            Offers::arc("first-owner", &[then, first], &handles),
            Offers::arc("second-owner", &[then, first], &handles),
        ])
        .err()
        .unwrap_or_else(|| panic!("two owners of {first} and {then} must fail the build"));
        assert_eq!(
            error.to_string(),
            collision_text(first, "first-owner", "second-owner"),
            "{first} is checked before {then}"
        );
    }
}

/// The one capability that offers a resource hands every capability that very
/// handle at bind; the workspace folders are its folders, and the process's
/// folder when nobody offers any.
#[test]
fn the_sole_offer_reaches_every_capability_at_bind() {
    let handles = Handles::new("/offered");
    let seen = Arc::new(Mutex::new(None));
    build(vec![
        Offers::arc(
            "owner",
            &[
                "workspace_dirs",
                "code_intelligence",
                "plugin_skill_roots",
                "plugin_mcp_servers",
                "session_memory",
            ],
            &handles,
        ),
        Arc::new(Bound(seen.clone())),
    ])
    .expect("one owner of each is valid");
    let bound = seen.lock().recover_poisoned().take().expect("bound");
    assert!(Arc::ptr_eq(
        &bound.code_intelligence().expect("code intelligence"),
        &handles.code_intelligence
    ));
    assert!(Arc::ptr_eq(
        &bound.plugin_skill_roots().expect("skill roots"),
        &handles.plugin_skill_roots
    ));
    assert!(Arc::ptr_eq(
        &bound.plugin_mcp_servers().expect("MCP servers"),
        &handles.plugin_mcp_servers
    ));
    assert!(Arc::ptr_eq(
        &bound.session_memory().expect("session memory"),
        &handles.session_memory
    ));
    assert_eq!(*bound.workspace_dirs(), [PathBuf::from("/offered")]);
    assert_eq!(
        bound.get::<WorkspaceDirs>(),
        Some(bound.workspace_dirs().to_vec())
    );

    build(vec![Arc::new(Bound(seen.clone()))]).expect("no owners is valid");
    let bound = seen.lock().recover_poisoned().take().expect("bound");
    assert_eq!(
        *bound.workspace_dirs(),
        [std::env::current_dir().expect("the process has a folder")]
    );
    assert_eq!(
        bound.get::<WorkspaceDirs>(),
        Some(bound.workspace_dirs().to_vec())
    );
    assert!(bound.code_intelligence().is_none());
    assert!(bound.session_memory().is_none());
}

/// `AgentBundle::new` over a runner of `capabilities`, built without a bundle.
fn new_bundle(capabilities: Vec<Arc<dyn Capability>>) -> Result<AgentBundle, BuildAgentError> {
    AgentBundle::new(
        runner_of(capabilities),
        Arc::new(Config::default()),
        Some("openai:test-model".parse().unwrap()),
        None,
        Vec::new(),
    )
}

/// `AgentBundle::new` refuses two owners of six of the nine resources and
/// accepts two owners of the other three.
#[test]
fn agent_bundle_new_checks_six_resources_today() {
    // `build_agent` checks all nine; this constructor checks six of them.
    let handles = Handles::new("/offered");
    for resource in NINE {
        let built = new_bundle(vec![
            Offers::arc("first-owner", &[resource], &handles),
            Offers::arc("second-owner", &[resource], &handles),
        ]);
        if SIX.contains(&resource) {
            let error = built
                .err()
                .unwrap_or_else(|| panic!("two owners of {resource} must be refused"));
            assert_eq!(
                error.to_string(),
                collision_text(resource, "first-owner", "second-owner")
            );
        } else {
            assert!(built.is_ok(), "two owners of {resource} pass");
        }
    }
}

/// `AgentBundle::new` reports the collision it checks first, as
/// [`two_collisions_at_once_report_the_one_checked_first`] does for
/// `build_agent`.
#[test]
fn agent_bundle_new_reports_the_collision_it_checks_first() {
    let handles = Handles::new("/offered");
    for pair in SIX.windows(2) {
        let (first, then) = (pair[0], pair[1]);
        let error = new_bundle(vec![
            Offers::arc("first-owner", &[then, first], &handles),
            Offers::arc("second-owner", &[then, first], &handles),
        ])
        .err()
        .unwrap_or_else(|| panic!("two owners of {first} and {then} must be refused"));
        assert_eq!(
            error.to_string(),
            collision_text(first, "first-owner", "second-owner"),
            "{first} is checked before {then}"
        );
    }
}

/// A capability set no bundle checked answers with the first capability's
/// working set and shell.
#[test]
fn a_set_built_without_a_bundle_takes_the_first_working_set_and_shell() {
    let first = Handles::new("/first");
    let second = Handles::new("/second");
    let runner = runner_of(vec![
        Offers::arc("first-owner", &["working_set", "shell"], &first),
        Offers::arc("second-owner", &["working_set", "shell"], &second),
    ]);
    let set = runner.capability_set();
    assert!(Arc::ptr_eq(
        &set.working_set().expect("a working set"),
        &first.working_set
    ));
    assert!(Arc::ptr_eq(&set.shell().expect("a shell"), &first.shell));
}

/// A capability whose tool generation is `0` still changes the combined
/// generation: its name is counted.
#[test]
fn a_capability_with_no_tools_still_counts_in_the_tools_generation() {
    let handles = Handles::new("/offered");
    let one: Vec<Arc<dyn Capability>> = vec![Offers::arc("one", &[], &handles)];
    let mut two = one.clone();
    two.push(Offers::arc("two", &[], &handles));
    assert_eq!(two[1].tools_generation(), 0);
    assert_ne!(
        crate::runtime::tools_generation_of(&one),
        crate::runtime::tools_generation_of(&two)
    );
}
