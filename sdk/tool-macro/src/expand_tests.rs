//! What `#[tool]` expands to for each shape of method and attribute, and the
//! message of each refusal: the tokens as text, as `proc_macro2` prints them.

use proc_macro2::TokenStream;

use super::expand_tool;

/// A `#[tool(attr)]` on `item`, and the text of what it expands to.
struct Case {
    name: &'static str,
    attr: &'static str,
    item: &'static str,
    expands_to: &'static str,
}

/// The text of what `#[tool(attr)]` on `item` expands to.
fn expand(case: &Case) -> String {
    let attr: TokenStream = case.attr.parse().expect("the attribute is tokens");
    let item: TokenStream = case.item.parse().expect("the item is tokens");
    expand_tool(attr, item).to_string()
}

/// Each case whose expansion is not the one pinned, with what it is now.
fn differences(cases: &[Case]) -> Vec<String> {
    cases
        .iter()
        .filter_map(|case| {
            let expanded = expand(case);
            (expanded != case.expands_to).then(|| format!("{}\t{expanded:?}", case.name))
        })
        .collect()
}

#[test]
fn each_shape_of_tool_expands_as_today() {
    let differences = differences(SHAPES);
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn each_refusal_says_why() {
    let differences = differences(REFUSALS);
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

/// A method with a receiver, with and without a context, and each of the
/// attribute's values: the method as written, then its builder.
const SHAPES: &[Case] = &[
    Case {
        name: "a_receiver_and_arguments",
        attr: "name = \"read\", description = \"Reads a file.\", verb = \"Read\"",
        item: "async fn read(&self, args: ReadArgs) -> Result<ToolResponse<ReadData>, Fault> { \
            read(args).await }",
        expands_to:
            "async fn read (& self , args : ReadArgs) -> Result < ToolResponse < ReadData > , \
            Fault > { read (args) . await } fn read_tool (& self) -> model :: Tool < \
            capabilities_core :: CapabilityContext > { { fn __assert_tool_metadata < A : \
            capabilities_core :: ToolArgs , R : capabilities_core :: ToolResult , > () { } \
            __assert_tool_metadata :: < ReadArgs , ToolResponse < ReadData > > () ; } let this \
            = (* self) . clone () ; let def = model :: ToolDef :: new (\"read\" , \"Reads a \
            file.\" , model :: slim_schema (serde_json :: to_value (schemars :: schema_for ! \
            (ReadArgs)) . unwrap_or_else (| _ | serde_json :: json ! ({ \"type\" : \"object\" \
            })) ,) ,) . with_display (model :: ToolDisplay :: new (\"Read\" , model :: \
            ToolTarget :: None)) ; model :: Tool :: typed (def , move | ctx : capabilities_core \
            :: CapabilityContext , args : ReadArgs | { let _ = ctx ; let this = this . clone () \
            ; async move { this . read (args) . await } } ,) }",
    },
    Case {
        name: "a_context_a_text_target_and_read_only",
        attr: "name = \"map\", description = \"Maps a folder.\", verb = \"Map\", target = \"map: \
            {path}\", read_only",
        item: "#[doc = \" Maps.\"] #[tracing::instrument(skip_all)] pub async fn map(&self, ctx: \
            CapabilityContext, args: MapArgs) -> Result<ToolResponse<MapData>, Fault> { \
            map(ctx, args).await }",
        expands_to:
            "# [doc = \" Maps.\"] # [tracing :: instrument (skip_all)] pub async fn map (& self \
            , ctx : CapabilityContext , args : MapArgs) -> Result < ToolResponse < MapData > , \
            Fault > { map (ctx , args) . await } pub fn map_tool (& self) -> model :: Tool < \
            capabilities_core :: CapabilityContext > { { fn __assert_tool_metadata < A : \
            capabilities_core :: ToolArgs , R : capabilities_core :: ToolResult , > () { } \
            __assert_tool_metadata :: < MapArgs , ToolResponse < MapData > > () ; } let this = \
            (* self) . clone () ; let def = model :: ToolDef :: new (\"map\" , \"Maps a \
            folder.\" , model :: slim_schema (serde_json :: to_value (schemars :: schema_for ! \
            (MapArgs)) . unwrap_or_else (| _ | serde_json :: json ! ({ \"type\" : \"object\" \
            })) ,) ,) . with_display (model :: ToolDisplay :: new (\"Map\" , model :: \
            ToolTarget :: Text (\"map: {path}\"))) ; model :: Tool :: typed (def , move | ctx : \
            capabilities_core :: CapabilityContext , args : MapArgs | { let ctx = ctx ; let \
            this = this . clone () ; async move { this . map (ctx , args) . await } } ,) . \
            read_only () }",
    },
    Case {
        name: "an_expression_target_external_content_and_deferred",
        attr: "name = \"fetch\", description = \"Fetches a page.\", verb = \"Fetch\", target = \
            model::ToolTarget::Path(\"url\"), external_content, deferred",
        item: "async fn t(&self, args: A) -> Result<R, E> { run(args) }",
        expands_to:
            "async fn t (& self , args : A) -> Result < R , E > { run (args) } fn t_tool (& \
            self) -> model :: Tool < capabilities_core :: CapabilityContext > { { fn \
            __assert_tool_metadata < A : capabilities_core :: ToolArgs , R : capabilities_core \
            :: ToolResult , > () { } __assert_tool_metadata :: < A , R > () ; } let this = (* \
            self) . clone () ; let def = model :: ToolDef :: new (\"fetch\" , \"Fetches a \
            page.\" , model :: slim_schema (serde_json :: to_value (schemars :: schema_for ! \
            (A)) . unwrap_or_else (| _ | serde_json :: json ! ({ \"type\" : \"object\" })) ,) \
            ,) . deferred () . with_display (model :: ToolDisplay :: new (\"Fetch\" , model :: \
            ToolTarget :: Path (\"url\"))) ; model :: Tool :: typed (def , move | ctx : \
            capabilities_core :: CapabilityContext , args : A | { let _ = ctx ; let this = this \
            . clone () ; async move { this . t (args) . await } } ,) . external_content () }",
    },
    Case {
        name: "a_canonical_identity",
        attr: "name = \"mcp__docs__search\", description = \"Searches the docs.\", canonical",
        item: "async fn t(&self, args: A) -> Result<R, E> { run(args) }",
        expands_to:
            "async fn t (& self , args : A) -> Result < R , E > { run (args) } fn t_tool (& \
            self) -> model :: Tool < capabilities_core :: CapabilityContext > { { fn \
            __assert_tool_metadata < A : capabilities_core :: ToolArgs , R : capabilities_core \
            :: ToolResult , > () { } __assert_tool_metadata :: < A , R > () ; } let this = (* \
            self) . clone () ; let def = model :: ToolDef :: new (\"mcp__docs__search\" , \
            \"Searches the docs.\" , model :: slim_schema (serde_json :: to_value (schemars :: \
            schema_for ! (A)) . unwrap_or_else (| _ | serde_json :: json ! ({ \"type\" : \
            \"object\" })) ,) ,) ; let def = match capabilities_core :: ToolIdentity :: parse \
            (\"mcp__docs__search\") { Some (identity) => def . with_display (identity . display \
            ()) , None => def , } ; model :: Tool :: typed (def , move | ctx : \
            capabilities_core :: CapabilityContext , args : A | { let _ = ctx ; let this = this \
            . clone () ; async move { this . t (args) . await } } ,) }",
    },
    Case {
        name: "guards_and_display_only",
        attr: "name = \"edit\", description = \"Edits a file.\", verb = \"Edit\", guards(reads = \
            \"path\", writes = \"to\", address = \"url\", command = \"command\", text = \
            \"text\"), display_only(before, after)",
        item: "async fn t(&self, args: A) -> Result<R, E> { run(args) }",
        expands_to:
            "async fn t (& self , args : A) -> Result < R , E > { run (args) } fn t_tool (& \
            self) -> model :: Tool < capabilities_core :: CapabilityContext > { { fn \
            __assert_tool_metadata < A : capabilities_core :: ToolArgs , R : capabilities_core \
            :: ToolResult , > () { } __assert_tool_metadata :: < A , R > () ; } let this = (* \
            self) . clone () ; let def = model :: ToolDef :: new (\"edit\" , \"Edits a file.\" \
            , model :: slim_schema (serde_json :: to_value (schemars :: schema_for ! (A)) . \
            unwrap_or_else (| _ | serde_json :: json ! ({ \"type\" : \"object\" })) ,) ,) . \
            guarding ([model :: GuardedArg :: path_read (\"path\") , model :: GuardedArg :: \
            path_written (\"to\") , model :: GuardedArg :: address (\"url\") , model :: \
            GuardedArg :: command (\"command\") , model :: GuardedArg :: text (\"text\")]) . \
            display_only ([\"before\" , \"after\"]) . with_display (model :: ToolDisplay :: new \
            (\"Edit\" , model :: ToolTarget :: None)) ; model :: Tool :: typed (def , move | \
            ctx : capabilities_core :: CapabilityContext , args : A | { let _ = ctx ; let this \
            = this . clone () ; async move { this . t (args) . await } } ,) }",
    },
];

/// Each way the attribute or the method is refused: the compile error alone.
const REFUSALS: &[Case] = &[
    Case {
        name: "a_verb_of_two_words",
        attr: "name = \"t\", description = \"d\", verb = \"Look up\"",
        item: "async fn t(&self, args: A) -> Result<R, E> { run(args) }",
        expands_to:
            ":: core :: compile_error ! { \"#[tool] `verb` must be one word in sentence case, \
            like \\\"Read\\\" or \\\"Map\\\"\" }",
    },
    Case {
        name: "a_verb_in_lower_case",
        attr: "name = \"t\", description = \"d\", verb = \"read\"",
        item: "async fn t(&self, args: A) -> Result<R, E> { run(args) }",
        expands_to:
            ":: core :: compile_error ! { \"#[tool] `verb` must be one word in sentence case, \
            like \\\"Read\\\" or \\\"Map\\\"\" }",
    },
    Case {
        name: "guards_that_are_not_pairs",
        attr: "name = \"t\", description = \"d\", verb = \"Read\", guards(path)",
        item: "async fn t(&self, args: A) -> Result<R, E> { run(args) }",
        expands_to:
            ":: core :: compile_error ! { \"#[tool] `guards` takes `kind = \\\"argument\\\"` \
            pairs, the kind one of `reads`, `writes`, `address`, `command`, `text`\" }",
    },
    Case {
        name: "a_guarded_argument_not_a_string",
        attr: "name = \"t\", description = \"d\", verb = \"Read\", guards(reads = path)",
        item: "async fn t(&self, args: A) -> Result<R, E> { run(args) }",
        expands_to:
            ":: core :: compile_error ! { \"#[tool] a guarded argument is its name, a string \
            literal\" }",
    },
    Case {
        name: "a_guarded_argument_of_no_kind",
        attr: "name = \"t\", description = \"d\", verb = \"Read\", guards(edits = \"path\")",
        item: "async fn t(&self, args: A) -> Result<R, E> { run(args) }",
        expands_to: ":: core :: compile_error ! { \"#[tool] a guarded argument's kind is `reads`, \
            `writes`, `address`, `command` or `text`\" }",
    },
    Case {
        name: "display_only_not_names",
        attr: "name = \"t\", description = \"d\", verb = \"Read\", display_only(\"before\")",
        item: "async fn t(&self, args: A) -> Result<R, E> { run(args) }",
        expands_to:
            ":: core :: compile_error ! { \"#[tool] `display_only` takes the names of result \
            `data` fields, like `display_only(before, after)`\" }",
    },
    Case {
        name: "a_name_not_a_string",
        attr: "name = t, description = \"d\", verb = \"Read\"",
        item: "async fn t(&self, args: A) -> Result<R, E> { run(args) }",
        expands_to: ":: core :: compile_error ! { \"#[tool] `name` must be a string literal\" }",
    },
    Case {
        name: "a_description_not_a_string",
        attr: "name = \"t\", description = d, verb = \"Read\"",
        item: "async fn t(&self, args: A) -> Result<R, E> { run(args) }",
        expands_to:
            ":: core :: compile_error ! { \"#[tool] `description` must be a string literal\" }",
    },
    Case {
        name: "an_unknown_argument",
        attr: "name = \"t\", description = \"d\", verb = \"Read\", hidden",
        item: "async fn t(&self, args: A) -> Result<R, E> { run(args) }",
        expands_to: ":: core :: compile_error ! { \"unknown #[tool] argument (expected `name = \
            \\\"...\\\"`, `description = \\\"...\\\"`, `verb = \\\"...\\\"`, `target = ...`, \
            `canonical`, `read_only`, `external_content`, `deferred`, `guards(...)`, \
            `display_only(...)`)\" }",
    },
    Case {
        name: "no_name",
        attr: "description = \"d\", verb = \"Read\"",
        item: "async fn t(&self, args: A) -> Result<R, E> { run(args) }",
        expands_to:
            ":: core :: compile_error ! { \"#[tool] requires a non-empty `name = \\\"...\\\"`\" }",
    },
    Case {
        name: "an_empty_name",
        attr: "name = \" \", description = \"d\", verb = \"Read\"",
        item: "async fn t(&self, args: A) -> Result<R, E> { run(args) }",
        expands_to:
            ":: core :: compile_error ! { \"#[tool] requires a non-empty `name = \\\"...\\\"`\" }",
    },
    Case {
        name: "no_description",
        attr: "name = \"t\", verb = \"Read\"",
        item: "async fn t(&self, args: A) -> Result<R, E> { run(args) }",
        expands_to: ":: core :: compile_error ! { \"#[tool] requires a non-empty `description = \
            \\\"...\\\"`\" }",
    },
    Case {
        name: "neither_a_verb_nor_canonical",
        attr: "name = \"t\", description = \"d\"",
        item: "async fn t(&self, args: A) -> Result<R, E> { run(args) }",
        expands_to:
            ":: core :: compile_error ! { \"#[tool] requires `verb = \\\"...\\\"` (one word, \
            like \\\"Read\\\") or `canonical`\" }",
    },
    Case {
        name: "canonical_and_a_verb",
        attr: "name = \"t\", description = \"d\", canonical, verb = \"Read\"",
        item: "async fn t(&self, args: A) -> Result<R, E> { run(args) }",
        expands_to:
            ":: core :: compile_error ! { \"#[tool] takes `canonical` or `verb`/`target`, not \
            both\" }",
    },
    Case {
        name: "canonical_and_a_target",
        attr: "name = \"t\", description = \"d\", canonical, target = \"x\"",
        item: "async fn t(&self, args: A) -> Result<R, E> { run(args) }",
        expands_to:
            ":: core :: compile_error ! { \"#[tool] takes `canonical` or `verb`/`target`, not \
            both\" }",
    },
    Case {
        name: "an_argument_that_is_a_pattern",
        attr: "name = \"t\", description = \"d\", verb = \"Read\"",
        item: "async fn t(&self, (a, b): A) -> Result<R, E> { run(a, b) }",
        expands_to:
            ":: core :: compile_error ! { \"#[tool] arg must be a plain `name: Type` parameter\" \
            }",
    },
    Case {
        name: "no_receiver",
        attr: "name = \"t\", description = \"d\", verb = \"Read\"",
        item: "async fn t(args: A) -> Result<R, E> { run(args) }",
        expands_to: ":: core :: compile_error ! { \"#[tool] method must take `&self`\" }",
    },
    Case {
        name: "no_arguments",
        attr: "name = \"t\", description = \"d\", verb = \"Read\"",
        item: "async fn t(&self) -> Result<R, E> { run() }",
        expands_to:
            ":: core :: compile_error ! { \"#[tool] method must take args, or CapabilityContext \
            plus args\" }",
    },
    Case {
        name: "three_arguments",
        attr: "name = \"t\", description = \"d\", verb = \"Read\"",
        item: "async fn t(&self, ctx: C, args: A, more: M) -> Result<R, E> { run(args) }",
        expands_to:
            ":: core :: compile_error ! { \"#[tool] method must take args, or CapabilityContext \
            plus args\" }",
    },
    Case {
        name: "a_return_that_is_not_a_result",
        attr: "name = \"t\", description = \"d\", verb = \"Read\"",
        item: "async fn t(&self, args: A) -> String { run(args) }",
        expands_to:
            ":: core :: compile_error ! { \"#[tool] returns `Result<T, E>`, whose `T` must \
            derive `ToolResult`\" }",
    },
    Case {
        name: "an_item_that_is_not_a_method",
        attr: "name = \"t\", description = \"d\", verb = \"Read\"",
        item: "struct Tool;",
        expands_to: ":: core :: compile_error ! { \"expected `fn`\" }",
    },
    Case {
        name: "an_attribute_that_does_not_parse",
        attr: "name = ",
        item: "async fn t(&self, args: A) -> Result<R, E> { run(args) }",
        expands_to:
            ":: core :: compile_error ! { \"unexpected end of input, expected an expression\" }",
    },
];
