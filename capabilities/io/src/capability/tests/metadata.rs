//! The io capability's metadata: its instructions, tools and settings.

use crate::capability::*;
use capabilities_core::Capability;

/// The io capability's instructions are the one place the tool boundaries
/// are written: each of its five tools is named in the workflow step where
/// the model uses it.
#[test]
fn instructions_name_each_tool_in_its_workflow_step() {
    let steps = LocalIo::new().instructions();
    let text = |step: WorkflowStep| -> String {
        steps
            .iter()
            .filter(|i| i.step == step)
            .map(|i| i.text.as_str())
            .collect()
    };
    let inspect = text(WorkflowStep::Inspect);
    assert!(inspect.contains("`read`") && inspect.contains("`text_search`"));
    assert!(
        inspect.contains("not with `cat` in `bash`: `edit` works from the lines `read` returned"),
        "looking at files is an inspect rule, said where the model looks: {inspect}"
    );
    assert!(
        inspect.contains("`read` only a path the user gave or a tool result showed")
            && inspect.contains("`read` its folder first")
            && inspect.contains("Do not guess a path from another language's habits"),
        "the model reads only paths it has seen: {inspect}"
    );
    assert!(
        !inspect.contains("sandbox"),
        "where the commands run is said under test: {inspect}"
    );
    let modify = text(WorkflowStep::Modify);
    assert!(modify.contains("`edit`") && modify.contains("`write`"));
    assert!(modify.contains("copy `old_str` exactly from the numbered lines a `read` returned"));
    let test = text(WorkflowStep::Test);
    // Windows says which bash it is, and how to write a path for it.
    let windows = if cfg!(windows) {
        include_str!("../../prompts/WINDOWS.md").trim_end()
    } else {
        ""
    };
    assert_eq!(
        test,
        format!("`bash` runs builds, tests and scripts.{windows}")
    );
    assert!(
        !test.contains("`read`"),
        "the boundary is said once, in inspect: {test}"
    );
    assert!(text(WorkflowStep::Report).is_empty());
}

/// A 7B-14B model stumbles on wide schemas: it repeats default values on
/// every call and mixes `path` up with the glob parameters. The
/// `text_search` wire schema stays at four arguments, the pattern the only
/// required one.
#[test]
fn text_search_schema_stays_narrow() {
    let tools = LocalIo::new().tools();
    let def = &tools
        .iter()
        .find(|tool| tool.def.name == "text_search")
        .expect("text_search is advertised")
        .def;
    let params = def.parameters["properties"]
        .as_object()
        .expect("an object schema");
    let mut names: Vec<&str> = params.keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(names, ["case_insensitive", "path", "pattern", "regex"]);
    assert_eq!(def.parameters["required"], serde_json::json!(["pattern"]));
}

/// The words the model reads of `text_search` and of `bash`'s `background`.
#[test]
fn the_model_facing_text_of_text_search_and_the_bash_background() {
    let tools = LocalIo::new().tools();
    let def = |name: &str| {
        &tools
            .iter()
            .find(|tool| tool.def.name == name)
            .expect("the tool is advertised")
            .def
    };
    assert_eq!(
        def("text_search").description,
        "Find text in the workspace's files. Each match comes back as `file:line: text`. Give a plain string, or set `regex` to true for a regular expression."
    );
    assert_eq!(
        def("bash").parameters["properties"]["background"]["description"],
        "True starts the command in the background and returns after 2 s, or as soon as it ends: for test suites, builds and servers. Then `wait`. One background job at a time."
    );
    assert!(
        def("bash").parameters["properties"]
            .get("timeout")
            .is_none(),
        "how long a call stays on a command is the harness's, not an argument"
    );
}

/// A `read` that ends with a shell line to run, and the `bash` result of
/// that line: the hint to use the structured tools is not said of it, nor
/// used up. The next command that only reads gets it, once, and a line that
/// writes a file never does. End to end through the tools' own handlers.
#[tokio::test]
async fn bash_does_not_hint_at_the_shell_line_a_read_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let big = dir.path().join("big.log");
    std::fs::write(&big, vec![b'x'; 1_000_001]).unwrap();
    let io = LocalIo::with_workspace(vec![dir.path().to_path_buf()])
        .unwrap()
        .without_sandbox();
    let mut ctx = CapabilityContext::detached();
    ctx.run.id = Arc::from("turn-1");
    let tools = io.tools();
    let call = |name: &'static str, args: serde_json::Value| {
        let tool = tools.iter().find(|tool| tool.def.name == name).unwrap();
        let ctx = ctx.clone();
        async move {
            let out = (tool.handler)(ctx, args).await.unwrap();
            serde_json::from_str::<serde_json::Value>(&out).unwrap()
        }
    };
    let hint_of = |out: &serde_json::Value| out["data"]["inspection_hint"].is_string();

    // Too large for `read`: the result asks for a line with `bash`.
    let read = call("read", serde_json::json!({"path": "big.log"})).await;
    assert!(read["next"].as_str().unwrap().contains("`bash`"), "{read}");
    let line = format!("grep -n ERROR '{}'", big.display());
    let asked = call("bash", serde_json::json!({"command": line})).await;
    assert!(!hint_of(&asked), "{asked}");
    // A variant of that line, with the path another way, is that line too.
    let ranged = format!("head -n 400 \"{}\" | tail -n 200", big.display());
    assert!(!hint_of(
        &call("bash", serde_json::json!({"command": ranged})).await
    ));
    // A line that writes a file is never an inspection.
    let written = call(
        "bash",
        serde_json::json!({"command": "cat > out.txt << 'EOF'\nx\nEOF"}),
    )
    .await;
    assert!(!hint_of(&written), "{written}");
    // The first command that only reads gets the hint; the second does not.
    assert!(hint_of(
        &call("bash", serde_json::json!({"command": "ls"})).await
    ));
    assert!(!hint_of(
        &call("bash", serde_json::json!({"command": "ls -la"})).await
    ));
}

/// The permission gate reads the text a `write` and an `edit` put in a file
/// by these argument names (`capabilities_core`): the tools must still take
/// them.
#[test]
fn the_gates_argument_names_are_the_tools() {
    let tools = LocalIo::new().tools();
    let args = |name: &str| -> Vec<String> {
        let def = &tools
            .iter()
            .find(|tool| tool.def.name == name)
            .expect("the tool is advertised")
            .def;
        def.parameters["properties"]
            .as_object()
            .expect("an object schema")
            .keys()
            .cloned()
            .collect()
    };
    for name in ["read", "write", "edit"] {
        assert!(args(name).contains(&capabilities_core::PATH_ARG.to_string()));
    }
    assert!(args("write").contains(&capabilities_core::CONTENT_ARG.to_string()));
    assert!(args("edit").contains(&capabilities_core::REPLACEMENT_ARG.to_string()));
}

/// A file's content before and after a write or an edit is for the
/// frontend's diff: the model's copy of the result goes without it, and
/// without the flag that says the copies were capped.
#[test]
fn write_and_edit_declare_their_diff_copies_display_only() {
    let io = LocalIo::new();
    assert_eq!(
        io.write_tool().def.display_only,
        ["before", "after", "truncated", "unchanged"]
    );
    assert_eq!(
        io.edit_tool().def.display_only,
        ["before", "after", "truncated"]
    );
    assert!(io.read_tool().def.display_only.is_empty());
}

/// That a `bash` result is the status of a job's command sent again, not
/// a new run, is for the frontends' tie of that step to the job's first
/// step: the model's copy goes without it.
#[test]
fn bash_declares_the_status_repeat_display_only() {
    assert_eq!(LocalIo::new().bash_tool().def.display_only, ["again"]);
}

/// The number of the job a `wait` or a `stop` is about is for the
/// frontend's link to the step that started it: the model's copy goes
/// without it, and `job` keeps its one meaning for the model, a job that
/// still runs.
#[test]
fn wait_and_stop_declare_the_job_they_are_about_display_only() {
    let io = LocalIo::new();
    assert_eq!(io.wait_tool().def.display_only, ["of_job"]);
    assert_eq!(io.stop_tool().def.display_only, ["of_job"]);
}

/// Every sandbox tool must carry a non-empty description: a tool whose
/// `#[tool(...)]` omits `description` fails here. A parameter field without
/// its `#[field(description)]` does not compile (`ToolArgs`).
#[test]
fn tool_metadata_is_complete() {
    capabilities_core::check_tool_metadata(&LocalIo::new().tools()).unwrap();
    capabilities_core::check_tool_display(&LocalIo::new().tools()).unwrap();
}

/// The welcome names the workspace's languages, most files first.
#[test]
fn languages_are_named_most_files_first() {
    let root = tempfile::tempdir().unwrap();
    for file in ["a.rs", "b.rs", "c.py"] {
        std::fs::write(root.path().join(file), "x").unwrap();
    }
    let io = LocalIo::with_workspace(vec![root.path().to_path_buf()]).unwrap();
    let languages = Provided::of(&io)
        .take::<dyn CodeIntelligence>()
        .unwrap()
        .languages();
    assert_eq!(languages.first().map(String::as_str), Some("rust"));
    assert!(languages.iter().any(|language| language == "python"));
}

#[test]
fn empty_workspace_is_rejected_without_panicking() {
    let error = LocalIo::with_workspace(Vec::new())
        .err()
        .expect("empty roots must be rejected");
    assert_eq!(error, LocalIoBuildError::EmptyWorkspace);
}
