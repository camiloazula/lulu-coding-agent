//! The install gate abstains where a private index may be in play: by a flag,
//! by a variable on the line, by a variable in lulu's own environment, or by a
//! config file.

use super::*;
use crate::private_registry::{
    config_names_a_private_registry, names_a_private_registry_within, private_ecosystems_in, Places,
};
use async_trait::async_trait;
use capabilities_core::ToolGates;
use serde_json::json;
use std::time::Duration;

/// A registry that has every package and remembers what it was asked.
struct Asked(Mutex<Vec<String>>);

#[async_trait]
impl PackageRegistry for Asked {
    async fn exists(&self, _ecosystem: Ecosystem, name: &str) -> Option<bool> {
        self.0.lock().unwrap().push(name.to_string());
        Some(true)
    }
}

fn named(command: &str) -> Vec<String> {
    parse_install_packages(command)
        .into_iter()
        .map(|(_, name)| name)
        .collect()
}

/// The environment's variable names of `pairs` (a value is never read).
fn vars(pairs: &[(&str, &str)]) -> Vec<std::ffi::OsString> {
    pairs.iter().map(|(name, _)| (*name).into()).collect()
}

/// The names the gate asks about for `command`, in `places` and an
/// environment of `environment`.
async fn asked_about(command: &str, places: &Places, environment: &[(&str, &str)]) -> Vec<String> {
    let asked = Arc::new(Asked(Mutex::new(Vec::new())));
    let capability = GroundingCapability::with_registry(asked.clone());
    let gate = capability
        .check_install(command, places, vars(environment))
        .await;
    assert!(matches!(gate, ToolGate::Proceed));
    let names = asked.0.lock().unwrap().clone();
    names
}

fn write(dir: &Path, relative: &str, text: &str) {
    let path = dir.join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A flag whose name holds `index`, `registry`, `find-links` or `source`, in
/// any form, means no name of the command is checked.
#[test]
fn a_flag_that_names_an_index_a_registry_links_or_a_source_abstains() {
    for line in [
        "pip install --default-index=https://x/simple numpy",
        "pip install --default-index https://x/simple numpy",
        "pip install --index-strategy first-index numpy",
        "pip install --index-url https://x/simple numpy",
        "pip install --no-index numpy",
        "pip install --find-links ./wheels numpy",
        "pip install --find-links=./wheels numpy",
        "pip install -i https://x/simple numpy",
        "pip install numpy -f ./wheels",
        "uv add --no-sources numpy",
        "uv add --index corp=https://x numpy",
        "uv pip install --Index-Url=https://x numpy",
        "npm install --@corp:registry=https://x lodash",
        "npm install --@corp:registry https://x lodash",
        "npm install --registry https://x lodash",
        "pnpm add --registry=https://x lodash",
        "cargo add --registry corp serde",
        "cargo install --index https://x ripgrep",
        "cargo install --source corp ripgrep",
    ] {
        assert!(named(line).is_empty(), "{line}: {:?}", named(line));
    }
    // A flag that only looks like one is not: `-f` is a flag, `-fix` is unknown
    // anyway, and a package or a value that holds the words is no flag.
    assert_eq!(
        named("pip install indexer-tools numpy"),
        ["indexer-tools", "numpy"]
    );
    assert_eq!(named("pip install --target index_dir numpy"), ["numpy"]);
}

/// An assignment whose variable name holds `INDEX`, `REGISTRY` or `FIND_LINKS`,
/// in any letter case, as a prefix or after `export`, means no name on the line
/// is checked.
#[test]
fn an_assignment_that_names_an_index_abstains() {
    for line in [
        "PIP_INDEX_URL=https://x/simple pip install numpy",
        "PIP_EXTRA_INDEX_URL=https://x pip install numpy",
        "UV_INDEX_URL=https://x uv add numpy",
        "UV_DEFAULT_INDEX=https://x uv add numpy",
        "PIP_FIND_LINKS=./wheels pip install numpy",
        "npm_config_registry=https://x npm install lodash",
        "NPM_CONFIG_REGISTRY=https://x npm install lodash",
        "YARN_NPM_REGISTRY_SERVER=https://x yarn add lodash",
        "CARGO_REGISTRIES_CORP_INDEX=https://x cargo add serde",
        "my_private_index=1 pip install numpy",
        "export PIP_INDEX_URL=https://x/simple; pip install numpy",
        "export Pip_Index_Url=https://x/simple\npip install numpy",
        "export artifactory_registry=https://x && npm i lodash",
        "export FIND_LINKS=./wheels\npip install numpy",
    ] {
        assert!(named(line).is_empty(), "{line}: {:?}", named(line));
    }
    // A version comparison is no assignment, and other variables are not
    // about an index.
    assert_eq!(named("pip install indexer==1.0"), ["indexer"]);
    assert_eq!(
        named("pip install 'registry-client>=2'"),
        ["registry-client"]
    );
    assert_eq!(
        named("PYTHONPATH=src pip install numpy"),
        Vec::<String>::new()
    );
    assert_eq!(named("export PATH=$PATH:bin; pip install numpy"), ["numpy"]);
}

#[test]
fn the_environment_names_the_ecosystems_with_a_private_index() {
    use Ecosystem::{Crates, Npm, Pypi};
    let nothing: Vec<Ecosystem> = Vec::new();
    assert_eq!(
        private_ecosystems_in(vars(&[("PATH", "/bin"), ("HOME", "/h")])),
        nothing
    );
    assert_eq!(
        private_ecosystems_in(vars(&[("PIP_INDEX_URL", "x")])),
        [Pypi]
    );
    assert_eq!(
        private_ecosystems_in(vars(&[("UV_FIND_LINKS", "x")])),
        [Pypi]
    );
    assert_eq!(
        private_ecosystems_in(vars(&[("poetry_http_basic_corp_index", "x")])),
        [Pypi]
    );
    assert_eq!(
        private_ecosystems_in(vars(&[("npm_config_registry", "x")])),
        [Npm]
    );
    assert_eq!(
        private_ecosystems_in(vars(&[("YARN_NPM_REGISTRY_SERVER", "x")])),
        [Npm]
    );
    assert_eq!(
        private_ecosystems_in(vars(&[("CARGO_REGISTRIES_CORP_INDEX", "x")])),
        [Crates]
    );
    assert_eq!(
        private_ecosystems_in(vars(&[
            ("PIP_INDEX_URL", "x"),
            ("PIP_EXTRA_INDEX_URL", "y"),
            ("NPM_CONFIG_REGISTRY", "z")
        ])),
        [Pypi, Npm]
    );
    // A name that holds the words but is not an ecosystem's: nothing.
    assert_eq!(
        private_ecosystems_in(vars(&[("SEARCH_INDEX", "x")])),
        nothing
    );
    assert_eq!(
        private_ecosystems_in(vars(&[("PIP_TIMEOUT", "5")])),
        nothing
    );
}

/// A variable of the environment lulu runs in means nothing is checked for
/// that ecosystem's commands, and the other ecosystems still are.
#[tokio::test]
async fn an_index_in_the_environment_abstains_for_its_ecosystem() {
    let places = Places::default();
    let line = "pip install numpy && npm install lodash && cargo add serde";
    assert_eq!(
        asked_about(line, &places, &[]).await,
        ["numpy", "lodash", "serde"]
    );
    assert_eq!(
        asked_about(line, &places, &[("PIP_INDEX_URL", "https://x")]).await,
        ["lodash", "serde"]
    );
    assert_eq!(
        asked_about(line, &places, &[("npm_config_registry", "https://x")]).await,
        ["numpy", "serde"]
    );
    assert_eq!(
        asked_about(
            line,
            &places,
            &[
                ("UV_INDEX_URL", "x"),
                ("NPM_CONFIG_REGISTRY", "y"),
                ("CARGO_REGISTRIES_C_INDEX", "z")
            ]
        )
        .await,
        Vec::<String>::new()
    );
}

/// An `.npmrc` is read per line: a registry that is not npm's abstains, and
/// the token line every logged-in user has does not.
#[test]
fn an_npmrc_line_is_a_private_registry_unless_it_is_npms() {
    use Ecosystem::Npm;
    let dir = tempfile::tempdir().unwrap();
    let places = Places {
        cwd: Some(dir.path().to_path_buf()),
        ..Places::default()
    };
    for (text, private) in [
        ("registry=https://corp/\n", true),
        ("@corp:registry=https://corp/\n", true),
        ("  @Corp:Registry = https://corp/\n", true),
        ("//registry.npmjs.org/:_authToken=x\n", false),
        ("registry=https://registry.npmjs.org/\n", false),
        (
            "//registry.npmjs.org/:_authToken=x\nregistry=https://corp/\n",
            true,
        ),
        (
            "# registry=https://corp/\n; registry=https://corp/\n",
            false,
        ),
        ("save-exact=true\n", false),
    ] {
        write(dir.path(), ".npmrc", text);
        assert_eq!(
            config_names_a_private_registry(Npm, &places),
            private,
            "{text:?}"
        );
    }
}

#[test]
fn a_config_file_that_sets_a_private_registry_is_found() {
    use Ecosystem::{Crates, Npm, Pypi};
    let cwd = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let places = |cwd: &tempfile::TempDir| Places {
        cwd: Some(cwd.path().to_path_buf()),
        roots: vec![root.path().to_path_buf()],
        home: Some(home.path().to_path_buf()),
        ..Places::default()
    };
    let none = |places: &Places| {
        [Npm, Pypi, Crates].map(|eco| config_names_a_private_registry(eco, places))
    };
    assert_eq!(none(&places(&cwd)), [false, false, false]);

    // npm: `.npmrc` with `registry`, in the current directory, a root or home.
    write(cwd.path(), ".npmrc", "//host/:_authToken=abc\n");
    assert_eq!(none(&places(&cwd)), [false, false, false]);
    for (folder, file) in [
        (cwd.path(), ".npmrc"),
        (root.path(), ".npmrc"),
        (home.path(), ".npmrc"),
    ] {
        write(folder, file, "@corp:registry=https://x\n");
        assert_eq!(none(&places(&cwd)), [true, false, false], "{folder:?}");
        write(folder, file, "save-exact=true\n");
    }
    assert_eq!(none(&places(&cwd)), [false, false, false]);

    // PyPI.
    for (folder, file, text) in [
        (
            cwd.path(),
            "pyproject.toml",
            "[[tool.uv.index]]\nurl = 'x'\n",
        ),
        (
            cwd.path(),
            "pyproject.toml",
            "[[tool.poetry.source]]\nname = 'c'\n",
        ),
        (
            root.path(),
            "pyproject.toml",
            "[[tool.pdm.source]]\nname = 'c'\n",
        ),
        (
            root.path(),
            "pyproject.toml",
            "[tool.uv.pip]\nindex-url = 'x'\n",
        ),
        (cwd.path(), "uv.toml", "index-url = 'x'\n"),
        (root.path(), "pip.conf", "[global]\nextra-index-url = x\n"),
        (
            home.path(),
            ".config/pip/pip.conf",
            "[global]\nindex-url = x\n",
        ),
        (home.path(), ".pip/pip.conf", "[global]\nindex-url = x\n"),
        (home.path(), ".config/uv/uv.toml", "[[index]]\nurl = 'x'\n"),
    ] {
        write(folder, file, text);
        assert_eq!(none(&places(&cwd)), [false, true, false], "{file}");
        write(
            folder,
            file,
            "[project]\nname = 'p'\n[global]\ntimeout = 5\n",
        );
        assert_eq!(none(&places(&cwd)), [false, false, false], "{file} unset");
    }
    // `pyproject.toml` is read for its own keys, not for a bare `index`.
    write(
        cwd.path(),
        "pyproject.toml",
        "[project]\nkeywords = ['index']\n",
    );
    assert_eq!(none(&places(&cwd)), [false, false, false]);

    // crates.io.
    for (folder, text) in [
        (cwd.path(), "[registries.corp]\nindex = 'x'\n"),
        (root.path(), "[source.crates-io]\nreplace-with = 'v'\n"),
        (home.path(), "[registries.corp]\nindex = 'x'\n"),
    ] {
        write(folder, ".cargo/config.toml", text);
        assert_eq!(none(&places(&cwd)), [false, false, true]);
        write(folder, ".cargo/config.toml", "[build]\njobs = 2\n");
    }
    assert_eq!(none(&places(&cwd)), [false, false, false]);

    // Only the first 64 KiB are read; a file that cannot be read is no match.
    write(
        cwd.path(),
        ".npmrc",
        &format!("{}\nregistry=https://x\n", "#".repeat(70_000)),
    );
    assert_eq!(none(&places(&cwd)), [false, false, false]);
    std::fs::remove_file(cwd.path().join(".npmrc")).unwrap();
    std::fs::create_dir(cwd.path().join(".npmrc")).unwrap();
    assert_eq!(none(&places(&cwd)), [false, false, false]);
    // No folder known at all: nothing to read.
    assert!(!config_names_a_private_registry(Npm, &Places::default()));
}

/// With such a file, no lookup is made for that ecosystem's names, recorded by
/// the stub registry; without it, the names are looked up.
#[tokio::test]
async fn a_config_file_with_a_private_registry_stops_the_lookup() {
    let cwd = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let places = Places {
        cwd: Some(cwd.path().to_path_buf()),
        roots: vec![cwd.path().to_path_buf()],
        home: Some(home.path().to_path_buf()),
        ..Places::default()
    };
    let line = "pip install numpy && npm install lodash && cargo add serde";
    assert_eq!(
        asked_about(line, &places, &[]).await,
        ["numpy", "lodash", "serde"]
    );

    write(cwd.path(), ".npmrc", "registry=https://x\n");
    assert_eq!(asked_about(line, &places, &[]).await, ["numpy", "serde"]);
    write(
        home.path(),
        ".config/pip/pip.conf",
        "[global]\nindex-url = x\n",
    );
    assert_eq!(asked_about(line, &places, &[]).await, ["serde"]);
    write(
        cwd.path(),
        ".cargo/config.toml",
        "[registries.corp]\nindex = 'x'\n",
    );
    assert_eq!(asked_about(line, &places, &[]).await, Vec::<String>::new());
}

/// The verb is the subcommand: the first word that is no flag after the
/// program, not any word of the line.
#[test]
fn the_verb_is_the_subcommand_not_any_word_of_the_line() {
    for line in [
        "uv run git add main.py",
        "uv run pip install numpy",
        "cargo run --bin cli add thing",
        "cargo build --features install",
        "git add install.py",
        "npm run install-hooks",
        "npm run add x",
        "npm test install",
        "pip show add",
        "pip list install",
        "poetry run pip install x",
        "poetry show add",
        "pnpm run add x",
        "yarn install x",
        "python3 pip install x",
        "python3 setup.py install",
        "python3 -m venv install",
        "uv pip show install",
        "uv install x",
    ] {
        assert!(named(line).is_empty(), "{line}: {:?}", named(line));
    }
    for (line, names) in [
        ("pip install x", vec!["x"]),
        ("pip3 --disable-pip-version-check install x", vec!["x"]),
        ("python -m pip install x", vec!["x"]),
        ("python3 -m pip --quiet install x", vec!["x"]),
        ("python3 -u -m pip install x", vec!["x"]),
        ("uv pip install x", vec!["x"]),
        ("uv add x", vec!["x"]),
        ("poetry add x", vec!["x"]),
        ("pdm add x", vec!["x"]),
        ("cargo add x", vec!["x"]),
        ("cargo install ripgrep", vec!["ripgrep"]),
        ("npm install x", vec!["x"]),
        ("npm i x", vec!["x"]),
        ("npm add x", vec!["x"]),
        ("npm --silent install x", vec!["x"]),
        ("yarn add x", vec!["x"]),
        ("pnpm add x", vec!["x"]),
        ("pnpm install x", vec!["x"]),
        ("pnpm i x", vec!["x"]),
    ] {
        assert_eq!(named(line), names, "{line}");
    }
}

/// A flag that is a switch in one tool and takes a value in another is
/// unknown, and abstains; so is `--optional`, a value in uv and Poetry.
#[test]
fn the_flags_that_differ_between_tools_are_unknown() {
    for line in [
        "uv add --optional extra x",
        "poetry add --optional x",
        "cargo add --optional serde",
        "cargo add --build serde",
        "pip install -e . numpy",
        "pip install --editable ./pkg numpy",
        "uv add --editable ./pkg numpy",
        "pip install -c constraints.txt numpy",
        "pip install --prefix /x numpy",
        "pip install --root /x numpy",
    ] {
        assert!(named(line).is_empty(), "{line}: {:?}", named(line));
    }
    assert_eq!(named("pip install --constraint c.txt numpy"), ["numpy"]);
}

/// `std::env::vars` panics on a variable that is not valid UTF-8, and a panic
/// in a gate is a refusal of every shell call: only the names are read, with
/// `vars_os`, and one that is not UTF-8 is ignored.
#[cfg(unix)]
#[test]
fn an_environment_name_that_is_not_utf8_is_ignored() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt as _;
    let bad = OsString::from_vec(vec![0xff, 0xfe]);
    let names = vec![
        bad.clone(),
        OsString::from("PIP_INDEX_URL"),
        OsString::from_vec(b"NPM_CONFIG_REGISTRY\xff".to_vec()),
    ];
    assert_eq!(private_ecosystems_in(names), [Ecosystem::Pypi]);
    assert_eq!(private_ecosystems_in([bad]), Vec::<Ecosystem>::new());
}

/// A variable that names a config file may set an index in it.
#[test]
fn a_variable_that_names_a_config_file_abstains() {
    use Ecosystem::{Npm, Pypi};
    for (name, eco) in [
        ("PIP_CONFIG_FILE", Pypi),
        ("pip_config_file", Pypi),
        ("UV_CONFIG_FILE", Pypi),
        ("NPM_CONFIG_USERCONFIG", Npm),
        ("npm_config_globalconfig", Npm),
    ] {
        assert_eq!(private_ecosystems_in(vars(&[(name, "x")])), [eco], "{name}");
    }
    assert_eq!(
        private_ecosystems_in(vars(&[("NPM_CONFIG_CACHE", "x")])),
        Vec::<Ecosystem>::new()
    );
    // On the line too.
    assert!(named("export PIP_CONFIG_FILE=./pip.conf; pip install numpy").is_empty());
}

/// A command that names no package reads nothing of the machine: not the
/// environment, the home directory nor a config file, and asks no registry.
/// A command that names one reads it once.
#[tokio::test]
async fn a_command_that_names_no_package_reads_nothing_of_the_machine() {
    use std::sync::atomic::Ordering;
    let asked = Arc::new(Asked(Mutex::new(Vec::new())));
    let capability = GroundingCapability::with_registry(asked.clone());
    let ctx = CapabilityContext::detached();
    for command in [
        "ls -la",
        "cat requirements.txt",
        "pip list",
        "pip install -r requirements.txt",
        "git add install.py",
        "npm install",
        "echo $(pip install numpy)",
    ] {
        let mut args = json!({ "command": command });
        assert!(
            matches!(
                capability
                    .before_tool_egress(&ctx, "bash", false, &mut args)
                    .await,
                ToolGate::Proceed
            ),
            "{command}"
        );
        assert_eq!(
            capability.ambient_reads.load(Ordering::SeqCst),
            0,
            "{command}"
        );
    }
    assert!(asked.0.lock().unwrap().is_empty());
    let mut args = json!({ "command": "pip install numpy" });
    capability
        .before_tool_egress(&ctx, "bash", false, &mut args)
        .await;
    assert_eq!(capability.ambient_reads.load(Ordering::SeqCst), 1);
    assert_eq!(*asked.0.lock().unwrap(), ["numpy"]);
}

/// Config files in the other places a private index hides.
#[test]
fn the_other_places_a_private_registry_hides_are_read() {
    use Ecosystem::{Crates, Npm, Pypi};
    let cwd = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let venv = tempfile::tempdir().unwrap();
    let system = tempfile::tempdir().unwrap();
    let system_file = system.path().join("pip.conf");
    let places = Places {
        cwd: Some(cwd.path().to_path_buf()),
        roots: vec![root.path().to_path_buf()],
        home: Some(home.path().to_path_buf()),
        virtual_env: Some(venv.path().to_path_buf()),
        system_files: vec![system_file],
    };
    let all = |places: &Places| {
        [Npm, Pypi, Crates].map(|eco| config_names_a_private_registry(eco, places))
    };
    assert_eq!(all(&places), [false, false, false]);

    // npm: a Yarn berry config.
    for folder in [cwd.path(), root.path(), home.path()] {
        write(
            folder,
            ".yarnrc.yml",
            "npmRegistryServer: 'https://corp/'\n",
        );
        assert_eq!(all(&places), [true, false, false], "{folder:?}");
        write(folder, ".yarnrc.yml", "nodeLinker: node-modules\n");
    }
    // crates.io: the legacy `.cargo/config`.
    for folder in [cwd.path(), root.path(), home.path()] {
        write(folder, ".cargo/config", "[registries.corp]\nindex = 'x'\n");
        assert_eq!(all(&places), [false, false, true], "{folder:?}");
        write(folder, ".cargo/config", "[build]\njobs = 2\n");
    }
    // PyPI: macOS's pip config, the virtual environment's, a system file.
    for (folder, file) in [
        (home.path(), "Library/Application Support/pip/pip.conf"),
        (venv.path(), "pip.conf"),
        (system.path(), "pip.conf"),
    ] {
        write(folder, file, "[global]\nindex-url = https://corp/simple\n");
        assert_eq!(all(&places), [false, true, false], "{file}");
        write(folder, file, "[global]\ntimeout = 5\n");
    }
    assert_eq!(all(&places), [false, false, false]);
    // Without the places, the same files are not looked at.
    write(venv.path(), "pip.conf", "[global]\nindex-url = x\n");
    write(system.path(), "pip.conf", "[global]\nindex-url = x\n");
    let bare = Places {
        cwd: Some(cwd.path().to_path_buf()),
        ..Places::default()
    };
    assert_eq!(all(&bare), [false, false, false]);
}

/// A config file that is not a regular file is no match and is never opened
/// (a pipe or a device would block): a folder, a link to one and a FIFO.
#[cfg(unix)]
#[tokio::test]
async fn a_config_file_that_is_not_a_regular_file_is_not_opened() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let places = Places {
        cwd: Some(dir.path().to_path_buf()),
        ..Places::default()
    };
    // A link to a folder.
    write(elsewhere.path(), "target/.keep", "x");
    std::os::unix::fs::symlink(elsewhere.path().join("target"), dir.path().join(".npmrc")).unwrap();
    assert!(!config_names_a_private_registry(Ecosystem::Npm, &places));
    // A link to a device.
    std::fs::remove_file(dir.path().join(".npmrc")).unwrap();
    std::os::unix::fs::symlink("/dev/null", dir.path().join(".npmrc")).unwrap();
    assert!(!config_names_a_private_registry(Ecosystem::Npm, &places));
    // A FIFO, where the system has `mkfifo`: opening it for reading would wait
    // for a writer for ever.
    std::fs::remove_file(dir.path().join(".npmrc")).unwrap();
    let made = std::process::Command::new("mkfifo")
        .arg(dir.path().join(".npmrc"))
        .status()
        .is_ok_and(|status| status.success());
    if made {
        let read = tokio::task::spawn_blocking(move || {
            config_names_a_private_registry(Ecosystem::Npm, &places)
        });
        let result = tokio::time::timeout(Duration::from_secs(10), read).await;
        assert!(matches!(result, Ok(Ok(false))), "{result:?}");
    }
}

/// A read that does not finish in time is taken as private: nothing is looked
/// up. One that finishes answers for itself, and a lost one fails open too.
#[tokio::test]
async fn a_config_read_that_takes_too_long_is_taken_as_private() {
    let slow = names_a_private_registry_within(Duration::from_millis(20), || {
        std::thread::sleep(Duration::from_millis(500));
        false
    })
    .await;
    assert!(slow, "a slow read counts as private");
    let quick_no = names_a_private_registry_within(Duration::from_secs(5), || false).await;
    assert!(!quick_no);
    let quick_yes = names_a_private_registry_within(Duration::from_secs(5), || true).await;
    assert!(quick_yes);
    let lost = names_a_private_registry_within(Duration::from_secs(5), || {
        std::panic::resume_unwind(Box::new("the reader panicked"))
    })
    .await;
    assert!(lost, "a lost read counts as private");
}
