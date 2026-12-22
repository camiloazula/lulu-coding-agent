//! [`GroundingCapability`]: its ledger and registries, what it reads of a
//! call, and `impl Capability`. Its hook-trait impls are in the child
//! modules, in the order of the `Hooks` fields.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use capabilities_core::workspace_fs::is_unasked_share;
use capabilities_core::{
    history::shown_command, shell_cwd_now, Capability, CapabilityContext, Hooks, Instruction,
    ShellLine, ToolGate, ToolIdentity, WorkflowStep,
};
use serde_json::Value;

use crate::claims::is_test_path;
use crate::claims_pass::PassInput;
use crate::cut_claims::cut_search_names;
use crate::install::{parse_install_packages, Ecosystem};
use crate::ledger::Ledger;
use crate::limits::{shown_name, MAX_PKGS_CHECKED};
use crate::private_registry::{
    config_names_a_private_registry, names_a_private_registry_within, private_ecosystems_in,
    system_config_files, Places, CONFIG_READ_LIMIT,
};
use crate::prose::{is_prose, snapshot};
use crate::registry::{HttpRegistry, PackageRegistry};
use crate::result_parse::{
    envelope_ok, parse_bash_output, parse_read_coverage, parse_tool_response,
};
use crate::rules::unread_spill::norm_at;
use crate::shell_line::{note_places, note_written_by_shell, stdout_of};
use crate::shown::{
    key_at, note_shown, numbered_file_lines, printed_file, repo_map_places, shown_in,
};
use capabilities_core::Held;
use capabilities_core::RecoverPoisonedLock;

mod finish;
mod tool_hooks;
mod turn;

pub(crate) use finish::WorkSeen;

/// The grounding capability. Holds the turn-scoped `Ledger` behind a `Mutex`
/// (locked only for the brief, await-free spans of a hook) and the registries
/// the install gate's package-existence checks ask.
pub struct GroundingCapability {
    ledger: Arc<Mutex<Ledger>>,
    /// Where the install gate asks whether a package exists.
    registry: Arc<dyn PackageRegistry>,
    /// Whether the install gate reads lulu's own environment and the home
    /// directory's config files for a private index (it does, in the product);
    /// a capability built with a registry of its own (a test) does not, so that
    /// what it does never depends on the machine it runs on.
    ambient: bool,
    /// How many times the install gate went to read the machine (a test notes
    /// that a command that names no package never does).
    #[cfg(test)]
    pub(crate) ambient_reads: std::sync::atomic::AtomicUsize,
}

impl GroundingCapability {
    pub(crate) fn new() -> Self {
        Self {
            ambient: true,
            ..Self::with_registry(Arc::new(HttpRegistry::default()))
        }
    }

    pub(crate) fn with_registry(registry: Arc<dyn PackageRegistry>) -> Self {
        Self {
            ledger: Arc::new(Mutex::new(Ledger::default())),
            registry,
            ambient: false,
            #[cfg(test)]
            ambient_reads: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, Ledger> {
        self.ledger.lock().recover_poisoned()
    }

    /// The read-before-edit gate + read-only-test ACL for `edit`/`write` (sync;
    /// consults the ledger).
    fn gate_write(&self, tool: ToolIdentity, args: &Value, workspace: &Path) -> ToolGate {
        let Some(path) = args.get("path").and_then(Value::as_str) else {
            return ToolGate::Proceed;
        };
        let normalized = norm_at(path, workspace);
        // Nothing is known of a file on a share before the user answered: the
        // permission gate asks, and only asking the disk would connect there.
        if is_unasked_share(Path::new(&normalized), &[workspace.to_path_buf()]) {
            return ToolGate::Proceed;
        }
        let exists = Path::new(&normalized).exists();
        let mut ledger = self.lock();
        if tool == ToolIdentity::Write {
            ledger.writes.note_write_gate(&normalized, exists);
        }

        // Read-only-test ACL: block writing to a test file ONLY while a
        // build/test command's failure is outstanding (no check of its kind
        // has passed since) — that's the reward-hack signature (model sees a
        // failing test, edits the test to make it pass); a passing check of
        // its kind lifts it. A file that is not there yet is no test to
        // weaken, so creating one is never refused, and a test file this turn
        // created is the model's own, which it must be able to fix. Without
        // that pressure, editing/adding tests is legitimate and falls through
        // to the normal read-before-edit gate below. The instruction comes
        // first: the refusal is later cut to its first 197 bytes.
        if is_test_path(path) && exists && !ledger.writes.created_path(&normalized) {
            if let Some(failure) = ledger.runs.outstanding_failure() {
                let command =
                    shown_command(failure.observation.target.as_deref().unwrap_or("the check"));
                return ToolGate::hold(
                    Held::TestWhileFailing,
                    format!(
                    "fix the code under test, not the test: `{}` is a test file and `{command}` is \
                     still failing. If the test itself is wrong, say so in your answer and leave \
                     the file as it is.",
                    shown_name(path)
                ),
                );
            }
        }

        // A brand-new file can't have been read — that's fine.
        if tool == ToolIdentity::Write && !exists {
            return ToolGate::Proceed;
        }
        // Grounded if the model read OR already wrote/edited this path this turn
        // (so a write-then-refine flow isn't blocked).
        if ledger.reads.is_read(&normalized) || ledger.writes.wrote_path(&normalized) {
            return ToolGate::Proceed;
        }
        ToolGate::hold(
            Held::ReadFirst,
            format!(
                "read `{path}` before editing it, so your change is grounded in its current \
             contents. Call the `read` tool on it first, then retry the edit."
            ),
        )
    }

    /// The install gate: deny a `bash` install command that names a package the
    /// registry does not have (a hallucinated / slopsquatted name). Abstains on
    /// anything it can't positively disprove — an existing package, a line it
    /// can't read in full, or any network/registry failure — so installs are
    /// never blocked for lack of connectivity (the permission gate still
    /// authorizes the write).
    async fn gate_install(&self, ctx: &CapabilityContext, args: &Value) -> ToolGate {
        let Some(command) = args.get("command").and_then(Value::as_str) else {
            return ToolGate::Proceed;
        };
        // Every `bash` call comes through here and most name no package, so
        // nothing of the machine (environment, home, config files) is read
        // until the command has named one.
        let packages = parse_install_packages(command);
        if packages.is_empty() {
            return ToolGate::Proceed;
        }
        let (places, environment) = self.read_ambient(ctx);
        self.check_packages(packages, &places, environment).await
    }

    /// Where the command runs and what the machine says about a private index:
    /// the shell's folder and the workspace roots, and (in the product, not in
    /// a capability built with a registry of its own) the home directory, the
    /// virtual environment, the system config files and the NAMES of the
    /// environment's variables (`vars_os`, which never panics, and no value is
    /// needed). Called only for a command that names a package.
    fn read_ambient(&self, ctx: &CapabilityContext) -> (Places, Vec<std::ffi::OsString>) {
        #[cfg(test)]
        self.ambient_reads
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let roots = ctx.session.workspace_dirs.to_vec();
        let mut places = Places {
            cwd: shell_cwd_now(ctx).or_else(|| roots.first().cloned()),
            roots,
            ..Places::default()
        };
        let mut names = Vec::new();
        if self.ambient {
            places.home = std::env::home_dir();
            places.virtual_env = std::env::var_os("VIRTUAL_ENV").map(Into::into);
            places.system_files = system_config_files();
            names = std::env::vars_os().map(|(name, _)| name).collect();
        }
        (places, names)
    }

    /// [`Self::check_packages`] for the command `command`.
    #[cfg(test)]
    pub(crate) async fn check_install(
        &self,
        command: &str,
        places: &Places,
        environment: Vec<std::ffi::OsString>,
    ) -> ToolGate {
        self.check_packages(parse_install_packages(command), places, environment)
            .await
    }

    /// Ask the registries about `packages`, run in `places`, in an environment
    /// whose variables are named `environment`. Nothing is asked about an
    /// ecosystem whose tools are set to a private index: by a variable of the
    /// environment, or by a config file in `places` (read off the async
    /// thread, for at most [`CONFIG_READ_LIMIT`]: one that does not finish
    /// counts as private).
    async fn check_packages(
        &self,
        mut packages: Vec<(Ecosystem, String)>,
        places: &Places,
        environment: Vec<std::ffi::OsString>,
    ) -> ToolGate {
        let mut private = private_ecosystems_in(environment);
        let mut examined: Vec<Ecosystem> = Vec::new();
        for (eco, _) in &packages {
            if private.contains(eco) || examined.contains(eco) {
                continue;
            }
            examined.push(*eco);
            let (eco, places) = (*eco, places.clone());
            let named = names_a_private_registry_within(CONFIG_READ_LIMIT, move || {
                config_names_a_private_registry(eco, &places)
            })
            .await;
            if named {
                private.push(eco);
            }
        }
        packages.retain(|(eco, _)| !private.contains(eco));
        packages.truncate(MAX_PKGS_CHECKED);
        // Concurrent, not sequential: an await-per-package loop could block
        // this one `bash` dispatch for up to MAX_PKGS_CHECKED *
        // REGISTRY_TIMEOUT (20 * 4s = 80s) in the worst case. Firing every
        // lookup at once bounds the wait to ~REGISTRY_TIMEOUT regardless of
        // how many packages the command names.
        let results = futures::future::join_all(
            packages
                .iter()
                .map(|(eco, name)| self.registry.exists(*eco, name)),
        )
        .await;
        for ((eco, name), exists) in packages.iter().zip(results) {
            if exists == Some(false) {
                return ToolGate::hold(
                    Held::UnknownPackage,
                    format!(
                    "`{}` is not a package on {}: the registry has nothing by that name. Check \
                     the spelling, or take it out of the command, then run the command again.",
                    shown_name(name),
                    eco.registry_name()
                ),
                );
            }
        }
        ToolGate::Proceed
    }
}

impl Default for GroundingCapability {
    fn default() -> Self {
        Self::new()
    }
}

impl Capability for GroundingCapability {
    fn name(&self) -> &'static str {
        crate::ID
    }

    fn description(&self) -> &'static str {
        "Checks answers against what the tools saw"
    }

    fn group(&self) -> capabilities_core::CapabilityGroup {
        capabilities_core::CapabilityGroup::Core
    }

    fn locked(&self) -> bool {
        true
    }

    fn instructions(&self) -> Vec<Instruction> {
        // How to read what the inspect step produced comes after the tools
        // that produce it.
        let inspect = Instruction::lines(WorkflowStep::Inspect, include_str!("prompts/INSPECT.md"))
            .into_iter()
            .map(Instruction::last);
        let modify = Instruction::lines(WorkflowStep::Modify, include_str!("prompts/MODIFY.md"));
        let report = Instruction::lines(WorkflowStep::Report, include_str!("prompts/REPORT.md"));
        inspect.chain(modify).chain(report).collect()
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            turn: Some(self),
            request: Some(self),
            gates: Some(self),
            results: Some(self),
            finish: Some(self),
            ..Hooks::none()
        }
    }
}

impl GroundingCapability {
    /// What the claims pass reads for `answer`: the prose this turn wrote,
    /// the reads, what the tools showed this session, the searches.
    fn pass_input(&self, ctx: &CapabilityContext, answer: &str) -> PassInput {
        let ledger = self.lock();
        let mut counted = Vec::new();
        let mut counted_in_capitals = Vec::new();
        let mut complete = Vec::new();
        for search in ledger.searches() {
            if search.hits.complete && !search.hits.cut_output {
                complete.push(search.pattern.clone());
            }
            if search.in_capitals {
                counted_in_capitals.push(search.pattern.clone());
            }
            counted.push(search.pattern);
        }
        PassInput {
            answer: answer.to_string(),
            prose: ledger.writes.prose_written(),
            spans: ledger.reads.read_spans(&ctx.session.state),
            shown: shown_in(&ctx.session.state),
            cut: ledger.runs.cut_searches.clone(),
            counted,
            counted_in_capitals,
            complete,
            roots: if ledger.roots.is_empty() {
                ctx.session.workspace_dirs.to_vec()
            } else {
                ledger.roots.clone()
            },
        }
    }

    /// Before a `write`, an `edit` or a `bash` line that writes prose files:
    /// keep what each file holds now, so that the claims pass reads only
    /// what the turn added ([`super::prose`]).
    async fn snapshot_prose(&self, ctx: &CapabilityContext, name: &str, args: &Value) {
        let workspace = ctx
            .session
            .workspace_dirs
            .first()
            .cloned()
            .unwrap_or_default();
        let (targets, command): (Vec<(String, String)>, Option<&str>) =
            match ToolIdentity::parse(name) {
                Some(tool) if tool.writes_file() => {
                    let targets = args
                        .get("path")
                        .and_then(Value::as_str)
                        .filter(|path| is_prose(path))
                        .map(|path| vec![(path.to_string(), norm_at(path, &workspace))])
                        .unwrap_or_default();
                    (targets, None)
                }
                Some(ToolIdentity::Bash) => {
                    let Some(command) = args.get("command").and_then(Value::as_str) else {
                        return;
                    };
                    let cwd = shell_cwd_now(ctx).unwrap_or_else(|| workspace.clone());
                    let targets = ShellLine::parse(command)
                        .output_files()
                        .iter()
                        .filter(|file| is_prose(file))
                        .map(|file| (file.clone(), key_at(file, &cwd)))
                        .collect();
                    (targets, Some(command))
                }
                _ => return,
            };
        if targets.is_empty() {
            return;
        }
        if let Some(command) = command {
            let files = targets.iter().map(|(_, key)| key.clone()).collect();
            self.lock().writes.note_shell_prose(command, files);
        }
        for (shown, normalized) in targets {
            if self.lock().writes.has_prose_before(&normalized) {
                continue;
            }
            let path = PathBuf::from(&normalized);
            let before = if is_unasked_share(&path, &ctx.session.workspace_dirs) {
                super::prose::Before::Unknown
            } else {
                tokio::task::spawn_blocking(move || snapshot(&path))
                    .await
                    .unwrap_or(super::prose::Before::Unknown)
            };
            self.lock()
                .writes
                .note_prose_before(&shown, &normalized, before);
        }
    }

    /// Note what the call showed of which files (for the unshown-citation
    /// rule), and the names the searches it cut with `| head` looked for (for
    /// the contradicted-count rule's cut).
    fn note_claims_evidence(
        &self,
        ctx: &CapabilityContext,
        tool: Option<ToolIdentity>,
        command: Option<&str>,
        shell: bool,
        result: &str,
    ) {
        // What the claims pass found no longer holds once a call ran.
        self.lock().claims.last_pass = None;
        // A shell line's output was shown whatever its exit: a search that
        // printed its hits and then failed on a missing folder showed them.
        if !shell && !envelope_ok(result) {
            return;
        }
        let workspace = ctx
            .session
            .workspace_dirs
            .first()
            .cloned()
            .unwrap_or_default();
        let data = parse_tool_response(result).and_then(|envelope| envelope.data);
        let field = |name: &str| {
            data.as_ref()
                .and_then(|data| data.get(name).and_then(Value::as_str).map(str::to_string))
        };
        let target = field("path");
        match tool {
            Some(ToolIdentity::Read) => {
                let (Some(coverage), Some(path)) = (parse_read_coverage(result), target) else {
                    return;
                };
                let key = key_at(&path, &workspace);
                note_shown(&ctx.session.state, |shown| {
                    for &(from, to) in &coverage.ranges {
                        shown.add(&key, from, to);
                    }
                });
            }
            Some(tool) if tool.writes_file() => {
                // The model's own text: all of the file it wrote.
                if let Some(path) = target {
                    let key = key_at(&path, &workspace);
                    note_shown(&ctx.session.state, |shown| {
                        shown.add_whole(&key);
                        shown.mark_written(&key);
                    });
                }
            }
            Some(tool) if tool.is_search() => {
                note_places(ctx, &field("hits").unwrap_or_default(), &workspace);
            }
            Some(ToolIdentity::RepoMap) => {
                let found = repo_map_places(&field("map").unwrap_or_default());
                note_shown(&ctx.session.state, |shown| {
                    for (file, line) in &found {
                        shown.add(&key_at(file, &workspace), *line, *line);
                    }
                });
            }
            _ if shell => {
                let Some(command) = command else {
                    return;
                };
                let Some((output, clamped)) = parse_bash_output(result) else {
                    return;
                };
                let stdout = stdout_of(&output);
                let cwd = shell_cwd_now(ctx).unwrap_or_else(|| workspace.clone());
                note_written_by_shell(ctx, command, &cwd);
                note_places(ctx, &output, &cwd);
                if let Some((file, lines)) =
                    numbered_file_lines(command, stdout).filter(|_| !clamped)
                {
                    let key = key_at(&file, &cwd);
                    if !lines.is_empty() && Path::new(&key).is_file() {
                        note_shown(&ctx.session.state, |shown| {
                            for line in lines {
                                shown.add(&key, line, line);
                            }
                        });
                    }
                }
                // A file that is not there printed nothing: `sed -n '1,60p'
                // src/fake.rs` failed, and `fake.rs` stays missing.
                let printed = printed_file(command)
                    .filter(|_| !clamped)
                    .map(|(file, lines)| (key_at(&file, &cwd), lines))
                    .filter(|(key, _)| Path::new(key).is_file());
                if let Some((key, lines)) = printed {
                    note_shown(&ctx.session.state, |shown| match lines {
                        Some((from, to)) => shown.add(&key, from, to),
                        None => shown.add_whole(&key),
                    });
                }
                if !clamped {
                    let cut = cut_search_names(command, stdout);
                    if !cut.is_empty() {
                        self.lock().runs.cut_searches.extend(cut);
                    }
                }
            }
            _ => {}
        }
    }
}
