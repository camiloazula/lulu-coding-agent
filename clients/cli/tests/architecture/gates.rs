//! The readers behind the gate checks: the recipes `just verify` runs, and what reaches GPUI.

use super::*;

/// The recipes `just verify` runs, in order: every gate. `no-sandbox` is the
/// one that is not whole-workspace: it builds the platform-without-a-sandbox
/// path of the crates that hold it (`docs/design/sandbox.md`).
const VERIFY: &[&str] = &[
    "format-check",
    "lint",
    "coverage",
    "no-sandbox",
    "deny",
    "notices-check",
];

/// One recipe of a justfile: its name, the recipes it depends on, its body.
struct Recipe<'a> {
    name: &'a str,
    deps: Vec<&'a str>,
    body: Vec<&'a str>,
}

/// The recipes of `justfile`: a header is an unindented `name args: deps`
/// line (not a `name := value` assignment); its body is the indented lines
/// under it.
fn recipes(justfile: &str) -> Vec<Recipe<'_>> {
    let mut out: Vec<Recipe<'_>> = Vec::new();
    for line in justfile.lines() {
        if line.starts_with([' ', '\t']) {
            if let Some(recipe) = out.last_mut() {
                recipe.body.push(line.trim());
            }
            continue;
        }
        let code = line.trim();
        if code.is_empty()
            || code.starts_with('#')
            || code.contains(":=")
            || code.starts_with("set ")
        {
            continue;
        }
        let Some((head, deps)) = code.split_once(':') else {
            continue;
        };
        let name = head.split_whitespace().next().unwrap_or_default();
        out.push(Recipe {
            name,
            deps: deps.split_whitespace().collect(),
            body: Vec::new(),
        });
    }
    out
}

/// What in `justfile` and the `cargo lint` alias breaks the one gate:
/// `verify` not running every gate, clippy or coverage leaving a package
/// out, or a recipe that picks another compiler.
pub(super) fn gate_violations(justfile: &str, cargo_config: &str) -> Vec<String> {
    let all = recipes(justfile);
    let mut violations = Vec::new();
    let body = |name: &str| {
        all.iter()
            .find(|recipe| recipe.name == name)
            .map(|recipe| recipe.body.join("\n"))
            .unwrap_or_default()
    };
    match all.iter().find(|recipe| recipe.name == "verify") {
        Some(verify) if verify.deps == VERIFY => {}
        Some(verify) => violations.push(format!(
            "`verify` runs {:?}, not every gate {VERIFY:?}",
            verify.deps
        )),
        None => violations.push("the justfile has no `verify`".to_string()),
    }
    let lint = cargo_config
        .lines()
        .find(|line| line.trim_start().starts_with("lint ="))
        .unwrap_or_default();
    // Each runs its tool on a line that names `--workspace` and excludes
    // nothing.
    for (what, lines, tool) in [
        ("`lint`", body("lint"), "cargo clippy"),
        ("`coverage`", body("coverage"), "cargo llvm-cov"),
        ("the `cargo lint` alias", lint.to_string(), "clippy"),
    ] {
        let whole = lines.lines().any(|line| {
            line.contains(tool)
                && line.split_whitespace().any(|word| word == "--workspace")
                && !line.contains("--exclude")
        });
        if !whole {
            violations.push(format!("{what} must cover the whole workspace: {lines}"));
        }
    }
    for recipe in &all {
        for line in &recipe.body {
            if line.contains("rustup run") || line.contains("cargo +") {
                violations.push(format!("`{}` picks another compiler: {line}", recipe.name));
            }
        }
    }
    violations
}

/// Every workspace member but [`APP`] that reaches a GPUI crate (a package
/// named `gpui` or `gpui-*`) in the resolved graph, through any kind of
/// dependency on any platform, with the path it takes.
pub(super) fn members_reaching_gpui() -> Vec<String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--locked"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run cargo metadata");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value =
        serde_json::from_slice(&output.stdout).expect("cargo metadata prints JSON");
    let name_of: BTreeMap<&str, &str> = metadata["packages"]
        .as_array()
        .expect("metadata has packages")
        .iter()
        .filter_map(|package| Some((package["id"].as_str()?, package["name"].as_str()?)))
        .collect();
    let deps_of: BTreeMap<&str, Vec<&str>> = metadata["resolve"]["nodes"]
        .as_array()
        .expect("metadata has a resolve graph")
        .iter()
        .filter_map(|node| {
            let deps = node["deps"]
                .as_array()?
                .iter()
                .filter_map(|dep| dep["pkg"].as_str())
                .collect();
            Some((node["id"].as_str()?, deps))
        })
        .collect();
    let is_gpui = |id: &str| {
        name_of
            .get(id)
            .is_some_and(|name| *name == "gpui" || name.starts_with("gpui-"))
    };
    let mut reaching = Vec::new();
    for member in metadata["workspace_members"]
        .as_array()
        .expect("metadata has workspace_members")
        .iter()
        .filter_map(Value::as_str)
    {
        if name_of.get(member) == Some(&APP) {
            continue;
        }
        // Breadth first, remembering how each crate was reached.
        let mut came_from: BTreeMap<&str, &str> = BTreeMap::new();
        let mut queue = std::collections::VecDeque::from([member]);
        while let Some(id) = queue.pop_front() {
            if is_gpui(id) {
                let mut path = vec![name_of[id]];
                let mut at = id;
                while let Some(from) = came_from.get(at) {
                    path.push(name_of[from]);
                    at = from;
                }
                path.reverse();
                reaching.push(path.join(" -> "));
                break;
            }
            for dep in deps_of.get(id).into_iter().flatten() {
                if *dep != member && !came_from.contains_key(dep) {
                    came_from.insert(dep, id);
                    queue.push_back(dep);
                }
            }
        }
    }
    reaching
}
