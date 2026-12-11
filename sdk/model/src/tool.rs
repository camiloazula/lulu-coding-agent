use std::{future::Future, pin::Pin, sync::Arc};

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::tool_display::{ToolDisplay, ToolLabel};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
    /// When `true`, this tool is withheld from the advertised tool list by
    /// default — only its name/description are surfaced (cheaply) until the
    /// `search_tools` meta-tool activates it, at which point its full schema is
    /// advertised. Pure *advertisement* metadata consumed by the `tool-search`
    /// capability's `before_request` filter: the handler stays registered, and
    /// providers build the wire `tools` block from `name`/`description`/
    /// `parameters` only, so this flag never reaches the model. Defaults to
    /// `false` (always advertised); set via [`ToolDef::deferred`].
    #[serde(default, skip_serializing_if = "is_false")]
    pub deferred: bool,
    /// When `true`, the `tool-search` discovery note does not name this
    /// (deferred) tool: it can only report that its capability has nothing
    /// configured, so naming it is noise in a small model's prompt. A worded
    /// `search_tools` does not match it either; its exact name loads it, and a
    /// direct call still runs it. Advertisement metadata like
    /// [`ToolDef::deferred`], never serialized to the model. Set via
    /// [`ToolDef::unlisted`].
    #[serde(default, skip_serializing_if = "is_false")]
    pub unlisted: bool,
    /// What the `tool-search` discovery note says of this (deferred) tool and
    /// the other hidden tools of its capability that share the line: one line
    /// names them all (`page_open, page_click: control a page`)
    /// instead of one line each. `None` gives the tool a line of its own, with
    /// its description's first sentence. Advertisement metadata like
    /// [`ToolDef::deferred`], never serialized to the model; a capability
    /// sets it on its tools in `Capability::tools`.
    #[serde(skip)]
    pub group: Option<&'static str>,
    /// How a person sees a call of this tool (a verb and its target), set
    /// with [`ToolDef::with_display`]; `None` for a tool that declared none
    /// ([`ToolDef::label`] then makes its name readable). Display only: it is
    /// never serialized, so it never reaches the model or a request's size.
    #[serde(skip)]
    pub display: Option<ToolDisplay>,
    /// The arguments a guard reads before a call runs, as the tool declared
    /// them ([`ToolDef::guarding`]): what each holds, so the approval gate
    /// judges a call by what its tool said and not by its name. Never
    /// serialized: it is the gate's, not the model's.
    #[serde(skip)]
    pub guarded: Vec<GuardedArg>,
    /// The keys of a result's `data` that only a frontend shows and the model
    /// never reads ([`ToolDef::display_only`]): a file's content before and
    /// after an edit, for the diff. The run loop sends the frontends the whole
    /// result, then puts the result without these keys in the model's
    /// history. Never serialized: it is the frontends', not the model's.
    #[serde(skip)]
    pub display_only: Vec<&'static str>,
    /// What the tool belongs to when its name does not say it for good (an MCP
    /// tool: its server's id and its own name there, since the exposed name can
    /// pass to another server, or to another tool of the server, when they
    /// change). The approval gate binds a session rule for the tool to it
    /// ([`ToolDef::owned_by`]), so an allow never carries over to another
    /// owner of the same name. Never serialized: it is the gate's.
    #[serde(skip)]
    pub owner: Option<String>,
    /// The name the tool has when nothing displaces it, when that is not the
    /// name it has now (an MCP plugin's main server `p` goes by `p/p` while the
    /// user has a server `p`: its `mcp__p__search` is then
    /// `mcp__p__p__search`). A plugin's hook that asks about the home name
    /// keeps being asked ([`ToolDef::at_home`]). Never serialized.
    #[serde(skip)]
    pub home_name: Option<String>,
}

/// What one argument of a tool holds, for the guard that reads it before
/// the call runs. A tool declares it with [`ToolDef::guarding`] (the
/// `#[tool]` macro's `guards(reads = "path", writes = "path", address =
/// "url", command = "command", text = "text")`), and the approval gate reads
/// the argument with the matching guard. What the gate does with a finding
/// is its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardedKind {
    /// A path on this machine the call reads: the file guard judges the
    /// read. A tool that is not read-only can still only read a path
    /// (`describe_image` sends the bytes on), so this is the tool's to say.
    PathRead,
    /// A path on this machine the call writes to: the file guard judges the
    /// write.
    PathWritten,
    /// An address the call fetches or sends: the URL guard reads it.
    Address,
    /// A shell line the call runs: the shell guard reads it.
    Command,
    /// Text that leaves the machine (typed into a page, sent to a server):
    /// the secrets guard reads it for a credential.
    Text,
}

/// One argument a guard reads: its name in the call's arguments, and what
/// it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuardedArg {
    pub arg: &'static str,
    pub kind: GuardedKind,
}

impl GuardedArg {
    /// The argument `arg` holds a path the call reads.
    #[must_use]
    pub const fn path_read(arg: &'static str) -> Self {
        Self {
            arg,
            kind: GuardedKind::PathRead,
        }
    }

    /// The argument `arg` holds a path the call writes to.
    #[must_use]
    pub const fn path_written(arg: &'static str) -> Self {
        Self {
            arg,
            kind: GuardedKind::PathWritten,
        }
    }

    /// The argument `arg` holds an address.
    #[must_use]
    pub const fn address(arg: &'static str) -> Self {
        Self {
            arg,
            kind: GuardedKind::Address,
        }
    }

    /// The argument `arg` holds a shell line.
    #[must_use]
    pub const fn command(arg: &'static str) -> Self {
        Self {
            arg,
            kind: GuardedKind::Command,
        }
    }

    /// The argument `arg` holds text that leaves the machine.
    #[must_use]
    pub const fn text(arg: &'static str) -> Self {
        Self {
            arg,
            kind: GuardedKind::Text,
        }
    }
}

/// `skip_serializing_if` predicate: omit `deferred` from serialized `ToolDef`s
/// when it's the `false` default (serde passes the field by reference).
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if requires a fn(&T) -> bool signature"
)]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn is_false(b: &bool) -> bool {
    !*b
}

impl ToolDef {
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        parameters: serde_json::Value,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            parameters,
            deferred: false,
            unlisted: false,
            group: None,
            display: None,
            guarded: Vec::new(),
            display_only: Vec::new(),
            owner: None,
            home_name: None,
        }
    }

    /// Declare the name the tool has when nothing displaces it
    /// ([`ToolDef::home_name`]). Chainable on [`ToolDef::new`].
    #[must_use]
    pub fn at_home(mut self, name: impl Into<String>) -> Self {
        self.home_name = Some(name.into());
        self
    }

    /// Declare what the tool belongs to ([`ToolDef::owner`]). Chainable on
    /// [`ToolDef::new`].
    #[must_use]
    pub fn owned_by(mut self, owner: impl Into<String>) -> Self {
        self.owner = Some(owner.into());
        self
    }

    /// Declare the arguments a guard reads before a call of this tool runs
    /// ([`GuardedArg`]). Chainable on [`ToolDef::new`]; the `#[tool]` macro
    /// emits it from `guards(...)`.
    #[must_use]
    pub fn guarding(mut self, args: impl IntoIterator<Item = GuardedArg>) -> Self {
        self.guarded.extend(args);
        self
    }

    /// Declare the keys of this tool's result `data` that only a frontend
    /// shows (a file before and after an edit, for its diff): the model's copy
    /// of the result goes without them. Chainable on [`ToolDef::new`]; the
    /// `#[tool]` macro emits it from `display_only(...)`.
    #[must_use]
    pub fn display_only(mut self, keys: impl IntoIterator<Item = &'static str>) -> Self {
        self.display_only.extend(keys);
        self
    }

    /// Declare how a call of this tool reads to a person. Chainable on
    /// [`ToolDef::new`]; the `#[tool]` macro emits it from `verb` and
    /// `target` (or `canonical`).
    #[must_use]
    pub fn with_display(mut self, display: ToolDisplay) -> Self {
        self.display = Some(display);
        self
    }

    /// What a step shows for a call with `args`: the declared display's
    /// label, else the tool's name made readable. Every frontend shows this.
    #[must_use]
    pub fn label(&self, args: &serde_json::Value) -> ToolLabel {
        self.display.as_ref().map_or_else(
            || ToolLabel::fallback(&self.name, args),
            |display| display.label(args),
        )
    }

    /// Mark this tool as deferred — withheld from the advertised set until
    /// `search_tools` loads it. Chainable on [`ToolDef::new`]; the `#[tool]`
    /// macro emits this when given the `deferred` flag.
    #[must_use]
    pub fn deferred(mut self) -> Self {
        self.deferred = true;
        self
    }

    /// Keep this (deferred) tool out of the `tool-search` discovery note and of
    /// worded searches; it stays callable by its name. Chainable on
    /// [`ToolDef::new`].
    #[must_use]
    pub fn unlisted(mut self) -> Self {
        self.unlisted = true;
        self
    }
}

pub(crate) type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

pub type ToolHandler<D> =
    Arc<dyn Fn(D, serde_json::Value) -> BoxFuture<Result<String, String>> + Send + Sync>;

/// Whether a tool's arguments decode into its argument type: `Err` is the
/// message the tool's own handler gives for them.
type ArgsCheck = Arc<dyn Fn(&serde_json::Value) -> Result<(), String> + Send + Sync>;

pub struct Tool<D> {
    pub def: ToolDef,
    pub handler: ToolHandler<D>,
    /// Decodes a call's arguments the way the handler does, without running
    /// it. Only a typed tool ([`Tool::typed`]) has one: the run loop asks it
    /// before a call is put to anyone for approval, so a call that can never
    /// run is answered with its decode error and not with a question. See
    /// [`Tool::check_args`].
    args_check: Option<ArgsCheck>,
    /// Whether the tool only observes the environment and never mutates it
    /// (no writes, no shell, no side effects). This single bit drives the
    /// permission gateway — read-only tools run without confirmation in any
    /// mode; writable tools (the default) are confirmed in `Manual` mode (bar
    /// a `bash` line that only reads inside the workspace) and allowed in
    /// `Bypass`. It is the SOLE access control: the agent is handed
    /// the full tool set, and whether a given call may mutate is decided here.
    /// Defaults to `false` (fail-safe: a tool is assumed to mutate, hence to
    /// need confirmation, unless it declares otherwise). Set it with
    /// [`Tool::read_only`].
    pub read_only: bool,
    /// Whether the tool returns text written outside the session (a web page,
    /// a search API), which the run loop marks as evidence, never
    /// instructions, before the model reads it. Set it with
    /// [`Tool::external_content`].
    pub external_content: bool,
}

// Hand-written so cloning a `Tool<D>` does NOT require `D: Clone` — `D` is only
// a handler argument type, never stored, so the bound a `#[derive(Clone)]`
// would add is spurious. The handler is an `Arc`, so this is a cheap refcount
// bump. Capabilities clone their tools into the assembled agent's tool set.
impl<D> Clone for Tool<D> {
    fn clone(&self) -> Self {
        Self {
            def: self.def.clone(),
            handler: self.handler.clone(),
            args_check: self.args_check.clone(),
            read_only: self.read_only,
            external_content: self.external_content,
        }
    }
}

impl<D: Clone + Send + 'static> Tool<D> {
    /// Build a tool from an existing [`ToolDef`], attaching a handler. The
    /// definition is the single source of name, description, and schema —
    /// callers never re-declare that metadata.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn from_def<F, Fut>(def: ToolDef, f: F) -> Self
    where
        F: Fn(D, serde_json::Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<String, String>> + Send + 'static,
    {
        Self {
            def,
            handler: Arc::new(move |deps, args| Box::pin(f(deps, args))),
            args_check: None,
            read_only: false,
            external_content: false,
        }
    }

    /// Build a tool from an existing [`ToolDef`] and a *typed* handler. The
    /// framework deserializes the model-provided JSON arguments into `A`, runs
    /// the handler, then serializes its `R` result back to the string result
    /// channel (pretty-printed, matching the hand-written `to_json()` path so
    /// the wire form is unchanged). This removes all `serde_json::Value`
    /// plumbing from tool authors — they write `async fn(&self, A) -> Result<R,
    /// String>` and the `#[tool]` macro wires the rest.
    ///
    /// A decode failure (the model sent arguments that don't fit `A`) and an
    /// encode failure (an unserializable `R`) both surface as ordinary tool
    /// errors rather than panicking the run loop.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn typed<A, R, F, Fut>(def: ToolDef, f: F) -> Self
    where
        A: DeserializeOwned + Send + 'static,
        R: Serialize + Send + 'static,
        F: Fn(D, A) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<R, String>> + Send + 'static,
    {
        let f = Arc::new(f);
        // Capture the parameter schema so the decoder can coerce loose,
        // weak-model-style literals (`"false"`, `"None"`) to the declared types
        // before the strict decode — see [`coerce_loose_args`].
        let schema = Arc::new(def.parameters.clone());
        let check_schema = Arc::clone(&schema);
        let mut tool = Self::from_def(def, move |deps, args| {
            let f = f.clone();
            let fut: BoxFuture<Result<String, String>> = match decode_args::<A>(args, &schema) {
                Ok(parsed) => Box::pin(async move {
                    let out = (f)(deps, parsed).await?;
                    serde_json::to_string_pretty(&out)
                        .map_err(|e| format!("tool result encode failed: {e}"))
                }),
                Err(err) => Box::pin(async move { Err(err) }),
            };
            fut
        });
        // The same decode the handler does, so the two never disagree on
        // which arguments are acceptable.
        tool.args_check = Some(Arc::new(move |args| {
            decode_args::<A>(args.clone(), &check_schema).map(drop)
        }));
        tool
    }
}

/// Decode a call's arguments into the tool's argument type `A`, after the
/// loose-literal coercion. The one decode of [`Tool::typed`]: its handler runs
/// it, and so does [`Tool::check_args`].
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn decode_args<A: DeserializeOwned>(
    args: serde_json::Value,
    schema: &serde_json::Value,
) -> Result<A, String> {
    serde_json::from_value::<A>(coerce_loose_args(args, schema))
        .map_err(|e| format!("tool argument decode failed: {e}"))
}

/// Drop from a generated JSON schema what a model never reads, and what only
/// costs it tokens on every request: the `$schema` URL, the Rust struct's name
/// as `title`, the struct's doc comment as the root `description`, numeric
/// `format`s (`int64`, `uint32`, `double`), and the `null` arm of an optional
/// field's `type` (a field missing from `required` is already optional). Applied
/// where lulu writes a schema (the `#[tool]` macro), never to a schema a remote
/// server supplies. A property that is itself named `title` is kept: only
/// schema nodes are touched, not the names of properties.
#[must_use]
pub fn slim_schema(mut schema: serde_json::Value) -> serde_json::Value {
    slim_node(&mut schema, true);
    schema
}

/// Give an object-typed root schema the `properties` map it may have left out.
/// schemars writes a no-argument tool (`struct Args {}`) as `{"type":"object"}`,
/// and a remote MCP server may do the same; llama.cpp-backed engines such as
/// Ollama answer that with HTTP 500 "properties must be an object", failing the
/// whole turn. Applied by the providers to what they put on the wire.
#[must_use]
pub fn with_object_properties(mut schema: serde_json::Value) -> serde_json::Value {
    if let Some(map) = schema.as_object_mut() {
        if map.get("type").and_then(serde_json::Value::as_str) == Some("object")
            && !map.contains_key("properties")
        {
            map.insert("properties".into(), serde_json::json!({}));
        }
    }
    schema
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn slim_node(node: &mut serde_json::Value, root: bool) {
    use serde_json::Value;
    let Some(map) = node.as_object_mut() else {
        return;
    };
    map.remove("$schema");
    map.remove("title");
    if root {
        map.remove("description");
    }
    if map
        .get("format")
        .and_then(Value::as_str)
        .is_some_and(|format| {
            format.starts_with("int")
                || format.starts_with("uint")
                || format == "float"
                || format == "double"
        })
    {
        map.remove("format");
    }
    let plain = match map.get("type") {
        Some(Value::Array(types)) if types.len() == 2 && types.iter().any(|t| t == "null") => {
            types.iter().find(|t| *t != "null").cloned()
        }
        _ => None,
    };
    if let Some(plain) = plain {
        map.insert("type".to_string(), plain);
        if let Some(Value::Array(members)) = map.get_mut("enum") {
            members.retain(|member| !member.is_null());
        }
    }
    for key in ["properties", "$defs", "definitions"] {
        if let Some(Value::Object(named)) = map.get_mut(key) {
            for schema in named.values_mut() {
                slim_node(schema, false);
            }
        }
    }
    for key in ["items", "additionalProperties", "contains"] {
        if let Some(schema) = map.get_mut(key) {
            slim_node(schema, false);
        }
    }
    for key in ["anyOf", "oneOf", "allOf", "prefixItems"] {
        if let Some(Value::Array(branches)) = map.get_mut(key) {
            for schema in branches {
                slim_node(schema, false);
            }
        }
    }
}

/// Coerce loose, weak-model-style literal arguments to the types the tool's
/// JSON schema declares, so a small model that sends the STRING `"false"` /
/// `"None"` for a boolean / optional field — or a JSON-encoded STRING
/// `"[{...}]"` for an array/object field — gets it accepted instead of a hard
/// "decode failed" error (a common, expensive failure mode for local models:
/// they emit Python-style `False`/`None` as strings, or stringify nested
/// structures, which strict serde rejects, forcing a wasted retry).
///
/// Schema-aware and conservative: a string value is only rewritten when the
/// field's declared type is boolean / integer / number / null / array / object
/// — NEVER a `string` field — so a legitimate text argument (e.g. searching for
/// the literal word "None") is left untouched. For array/object fields the
/// string must itself parse as JSON of the matching container type, else it is
/// left as-is. Values already of the right type are unchanged, so this is a
/// no-op on well-formed arguments.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn coerce_loose_args(
    mut args: serde_json::Value,
    schema: &serde_json::Value,
) -> serde_json::Value {
    use serde_json::Value;
    let Some(props) = schema.get("properties").and_then(Value::as_object) else {
        return args;
    };
    let Some(obj) = args.as_object_mut() else {
        return args;
    };

    // Drop an explicit `null` the model sent for a field whose declared type
    // does NOT allow null (e.g. a `Vec`/`String` with `#[serde(default)]`).
    // Keeping it fails strict serde decode ("invalid type: null, expected a
    // sequence" — the exact error a weak model hits when it pads an optional
    // arg like repo_map's `languages` with null); dropping the key lets the
    // field's `#[serde(default)]` apply instead. Nullable fields (`Option<T>`,
    // whose type includes "null") keep their `null` so it decodes to `None`.
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|names| names.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let drop_null_keys: Vec<String> = obj
        .iter()
        .filter(|(k, v)| {
            v.is_null()
                && props.get(k.as_str()).is_some_and(|f| {
                    !schema_type_names(f).is_empty() && !is_nullable(f, k, &required)
                })
        })
        .map(|(k, _)| k.clone())
        .collect();
    for k in drop_null_keys {
        obj.remove(&k);
    }

    for (key, val) in obj.iter_mut() {
        let Some(field) = props.get(key) else {
            continue;
        };
        let mut types = schema_type_names(field);
        if is_nullable(field, key, &required) && !types.iter().any(|t| t == "null") {
            types.push("null".to_string());
        }
        if let Some(coerced) = coerce_one(val, &types) {
            *val = coerced;
        }
    }
    args
}

/// Coerce one string value to the type the field's schema declares, returning
/// the replacement (or `None` to leave it as-is). Only string values are
/// candidates; the leading `!allows("string")` guards keep a legitimate text
/// argument whose value happens to be `"None"`/`"false"` untouched. Cases are
/// tried in order — null literal, boolean, integer-then-number, array/object —
/// so the documented integer-before-number ordering is preserved.
/// Whether the property `name` takes `null`: its type says so, or it is an
/// optional field (not in `required`) with no concrete default, which is how an
/// `Option<T>` reads once its schema is slimmed ([`slim_schema`]). A field with a
/// concrete serde default (a `Vec`, a `bool`) does not take `null`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn is_nullable(field: &serde_json::Value, name: &str, required: &[&str]) -> bool {
    let types = schema_type_names(field);
    if types.iter().any(|t| t == "null") {
        return true;
    }
    !required.contains(&name) && field.get("default").is_none_or(serde_json::Value::is_null)
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn coerce_one(val: &serde_json::Value, types: &[String]) -> Option<serde_json::Value> {
    use serde_json::Value;
    // Only string values are coercion candidates; take an owned, trimmed copy.
    let s = val.as_str()?.trim().to_owned();
    let allows = |t: &str| types.iter().any(|x| x == t);

    if allows("null") && is_null_literal(&s) {
        Some(Value::Null)
    } else if allows("boolean") && !allows("string") {
        parse_loose_bool(&s).map(Value::Bool)
    } else if (allows("integer") || allows("number")) && !allows("string") {
        // `number` fields also accept decimals; an `integer`-only field refuses
        // `"0.5"` so the strict decode surfaces the real mismatch.
        parse_loose_number(&s, allows("number"))
    } else if (allows("array") || allows("object")) && !allows("string") {
        // A weak model often stringifies a nested array/object (e.g.
        // `findings: "[{...}]"`). Parse it and accept only when the parsed
        // value is the declared container type, so a plain string can't be
        // silently reinterpreted.
        match serde_json::from_str::<Value>(&s) {
            Ok(parsed)
                if (allows("array") && parsed.is_array())
                    || (allows("object") && parsed.is_object()) =>
            {
                Some(parsed)
            }
            _ => None,
        }
    } else {
        None
    }
}

/// Parse a loose numeric string: integer first (the documented ordering), then
/// — only when `allow_float` — a finite `f64`. Returns `None` when neither
/// applies, so an `integer`-only field doesn't silently floor a decimal.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn parse_loose_number(s: &str, allow_float: bool) -> Option<serde_json::Value> {
    use serde_json::Value;
    if let Ok(n) = s.parse::<i64>() {
        return Some(Value::from(n));
    }
    if allow_float {
        if let Ok(f) = s.parse::<f64>() {
            if f.is_finite() {
                return Some(Value::from(f));
            }
        }
    }
    None
}

/// The JSON-Schema `type`(s) a field declares — `type` may be a single string
/// or an array (e.g. `["boolean", "null"]` for an `Option<bool>`).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn schema_type_names(field: &serde_json::Value) -> Vec<String> {
    match field.get("type") {
        Some(serde_json::Value::String(s)) => vec![s.clone()],
        Some(serde_json::Value::Array(a)) => a
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    }
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn is_null_literal(s: &str) -> bool {
    matches!(s.to_ascii_lowercase().as_str(), "null" | "none" | "nil")
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn parse_loose_bool(s: &str) -> Option<bool> {
    match s.to_ascii_lowercase().as_str() {
        "true" | "yes" => Some(true),
        "false" | "no" => Some(false),
        _ => None,
    }
}

impl<D> Tool<D> {
    /// Whether `args` decode into this tool's argument type, as its handler
    /// would decode them: `Err` carries the handler's own message. Only a
    /// typed tool ([`Tool::typed`], so every `#[tool]`) can say; a tool built
    /// with [`Tool::from_def`] decodes its own arguments inside its handler and
    /// answers `Ok` here. This never runs the tool: a call that fails it
    /// cannot run, and the run loop answers it with this message before any
    /// approval question.
    ///
    /// # Errors
    /// The decode error, when the arguments do not fit.
    pub fn check_args(&self, args: &serde_json::Value) -> Result<(), String> {
        self.args_check.as_ref().map_or(Ok(()), |check| check(args))
    }

    /// Declare that this tool only observes and never mutates the
    /// environment. This flag is the sole access control (see the `read_only`
    /// field): read-only tools run without confirmation at the approval gate —
    /// it does NOT gate which tools the agent receives (it is handed the full
    /// set). Chainable on top of [`Tool::from_def`] / [`Tool::typed`].
    pub fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }

    /// Declare that this tool returns text written outside the session, so
    /// the run loop marks its results as evidence, never instructions.
    /// Chainable like [`Tool::read_only`].
    #[must_use]
    pub fn external_content(mut self) -> Self {
        self.external_content = true;
        self
    }
}

#[cfg(test)]
mod coerce_tests {
    use super::coerce_loose_args;
    use serde_json::json;

    fn schema() -> serde_json::Value {
        // Mirrors what schemars emits for `Option<bool>` / `Option<Vec<_>>` /
        // `Option<usize>` plus a required string.
        json!({
            "type": "object",
            "properties": {
                "pattern": { "type": "string" },
                "regex": { "type": ["boolean", "null"] },
                "languages": { "type": ["array", "null"], "items": { "type": "string" } },
                "limit": { "type": ["integer", "null"] },
                "score": { "type": ["number", "null"] },
                // Non-nullable Vec with #[serde(default)] — mirrors repo_map's
                // `languages: Vec<String>` (the field that broke in practice),
                // which schemars gives a concrete `default`.
                "tags": { "type": "array", "items": { "type": "string" }, "default": [] },
            },
            "required": ["pattern"],
        })
    }

    #[test]
    fn coerces_string_false_to_bool() {
        let out = coerce_loose_args(json!({ "pattern": "x", "regex": "False" }), &schema());
        assert_eq!(out["regex"], json!(false));
    }

    #[test]
    fn coerces_string_none_to_null_for_array_and_int() {
        let out = coerce_loose_args(
            json!({ "pattern": "x", "languages": "None", "limit": "none" }),
            &schema(),
        );
        assert_eq!(out["languages"], json!(null));
        assert_eq!(out["limit"], json!(null));
    }

    #[test]
    fn coerces_numeric_string_to_integer() {
        let out = coerce_loose_args(json!({ "pattern": "x", "limit": "25" }), &schema());
        assert_eq!(out["limit"], json!(25));
    }

    #[test]
    fn coerces_decimal_string_to_number() {
        // A weak model sends "0.5" for a `number` field; the i64 parse fails, so
        // the f64 fallback applies.
        let out = coerce_loose_args(json!({ "pattern": "x", "score": "0.5" }), &schema());
        assert_eq!(out["score"], json!(0.5));
    }

    #[test]
    fn integer_field_rejects_decimal_string() {
        // "0.5" is not an integer; an `integer`-only field must NOT silently
        // floor it — it stays a string so the strict decode surfaces the real
        // mismatch rather than us fabricating a value.
        let out = coerce_loose_args(json!({ "pattern": "x", "limit": "0.5" }), &schema());
        assert_eq!(out["limit"], json!("0.5"));
    }

    #[test]
    fn drops_null_for_non_nullable_field_so_default_applies() {
        // A weak model pads an optional Vec arg with explicit null (the repo_map
        // `languages: null` failure). Its type doesn't allow null, so the key is
        // dropped — the field's #[serde(default)] then yields the empty default.
        let out = coerce_loose_args(json!({ "pattern": "x", "tags": null }), &schema());
        assert!(
            out.as_object().unwrap().get("tags").is_none(),
            "null for a non-nullable field must be dropped so serde default applies"
        );
        // The required string field's value is untouched.
        assert_eq!(out["pattern"], json!("x"));
    }

    #[test]
    fn keeps_null_for_nullable_field() {
        // `languages` is ["array","null"] (an Option) — null is valid and must
        // survive so it decodes to None.
        let out = coerce_loose_args(json!({ "pattern": "x", "languages": null }), &schema());
        assert_eq!(out["languages"], json!(null));
    }

    #[test]
    fn never_coerces_a_string_typed_field() {
        // The crucial safety property: a legitimate text argument whose VALUE
        // happens to be "None"/"false" must pass through untouched, because the
        // field's schema type is `string`.
        let out = coerce_loose_args(json!({ "pattern": "None", "regex": "false" }), &schema());
        assert_eq!(out["pattern"], json!("None"));
        assert_eq!(out["regex"], json!(false));
    }

    #[test]
    fn well_formed_args_are_unchanged() {
        let input = json!({ "pattern": "x", "regex": true, "languages": ["rust"], "limit": 10 });
        assert_eq!(coerce_loose_args(input.clone(), &schema()), input);
    }

    #[test]
    fn coerces_stringified_array_to_array() {
        // A weak model stringifies a nested array (`"[...]"`); coerce it to a real
        // array for the declared array field.
        let out = coerce_loose_args(
            json!({ "pattern": "x", "languages": "[\"rust\", \"go\"]" }),
            &schema(),
        );
        assert_eq!(out["languages"], json!(["rust", "go"]));
    }

    #[test]
    fn leaves_non_json_string_for_array_field_alone() {
        // A string that doesn't parse as a JSON array is left as-is, so a strict
        // decode still surfaces the real mismatch rather than us guessing.
        let out = coerce_loose_args(
            json!({ "pattern": "x", "languages": "rust, go" }),
            &schema(),
        );
        assert_eq!(out["languages"], json!("rust, go"));
    }
}

#[cfg(test)]
mod slim_tests {
    use super::slim_schema;
    use serde_json::json;

    /// A schemars 1 schema for `struct ReadArgs { path: String, start_line:
    /// Option<i64> }`, as printed on 2026-10-03.
    fn read_args() -> serde_json::Value {
        json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "description": "Arguments for `read`.",
            "properties": {
                "path": { "description": "File path.", "type": "string" },
                "start_line": {
                    "description": "First line.",
                    "format": "int64",
                    "type": ["integer", "null"]
                }
            },
            "required": ["path"],
            "title": "ReadArgs",
            "type": "object"
        })
    }

    #[test]
    fn rust_metadata_goes_and_what_the_model_reads_stays() {
        assert_eq!(
            slim_schema(read_args()),
            json!({
                "properties": {
                    "path": { "description": "File path.", "type": "string" },
                    "start_line": { "description": "First line.", "type": "integer" }
                },
                "required": ["path"],
                "type": "object"
            })
        );
    }

    #[test]
    fn a_property_named_title_is_kept_and_nested_definitions_are_slimmed() {
        let slim = slim_schema(json!({
            "title": "Args",
            "properties": {
                "title": { "type": "string", "title": "Title" },
                "limit": { "type": ["number", "null"], "format": "double" },
                "kind": { "$ref": "#/$defs/Kind" },
                "tags": { "type": "array", "items": { "type": "string", "title": "Tag" } }
            },
            "$defs": { "Kind": { "title": "Kind", "type": "string", "enum": ["a", "b"] } },
            "type": "object"
        }));
        assert!(slim["properties"].get("title").is_some(), "{slim}");
        assert!(slim["properties"]["title"].get("title").is_none(), "{slim}");
        assert_eq!(slim["properties"]["limit"], json!({ "type": "number" }));
        assert!(slim["properties"]["tags"]["items"].get("title").is_none());
        assert_eq!(
            slim["$defs"]["Kind"],
            json!({ "type": "string", "enum": ["a", "b"] })
        );
        assert_eq!(
            slim["properties"]["kind"],
            json!({ "$ref": "#/$defs/Kind" })
        );
    }

    #[test]
    fn a_union_that_is_more_than_optional_is_left_alone() {
        let kept = json!({ "type": ["string", "integer", "null"] });
        assert_eq!(slim_schema(kept.clone()), kept);
        let branches = json!({ "anyOf": [ { "type": "string" }, { "type": "null" } ] });
        assert_eq!(slim_schema(branches.clone()), branches);
    }

    #[test]
    fn defaults_survive_because_strict_mode_reads_them() {
        let slim = slim_schema(json!({
            "properties": {
                "prompt": { "type": ["string", "null"], "default": null },
                "regex": { "type": "boolean", "default": false }
            },
            "type": "object"
        }));
        assert_eq!(slim["properties"]["prompt"]["default"], json!(null));
        assert_eq!(slim["properties"]["regex"]["default"], json!(false));
    }

    #[test]
    fn an_optional_enum_loses_its_null_member_with_its_null_type() {
        let slim = slim_schema(json!({
            "type": ["string", "null"],
            "enum": ["a", "b", null]
        }));
        assert_eq!(slim, json!({ "type": "string", "enum": ["a", "b"] }));
    }
}

#[cfg(test)]
mod slim_coercion_tests {
    use super::{coerce_loose_args, slim_schema, with_object_properties};
    use serde_json::json;

    #[test]
    fn a_no_argument_object_schema_gains_an_empty_properties_map() {
        assert_eq!(
            with_object_properties(json!({ "type": "object" })),
            json!({ "type": "object", "properties": {} })
        );
        let kept = json!({ "type": "object", "properties": { "a": { "type": "string" } } });
        assert_eq!(with_object_properties(kept.clone()), kept);
        assert_eq!(
            with_object_properties(json!({ "type": "string" })),
            json!({ "type": "string" })
        );
    }

    /// The schema of `struct { path: String, limit: Option<i64>, prompt:
    /// #[serde(default)] Option<String>, tags: #[serde(default)] Vec<String> }`
    /// after slimming.
    fn slimmed() -> serde_json::Value {
        slim_schema(json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": "Args",
            "type": "object",
            "properties": {
                "path": { "type": "string" },
                "limit": { "type": ["integer", "null"], "format": "int64" },
                "prompt": { "type": ["string", "null"], "default": null },
                "tags": { "type": "array", "items": { "type": "string" }, "default": [] }
            },
            "required": ["path"]
        }))
    }

    /// The repair a weak model needs: it writes the word for "nothing" where an
    /// optional argument goes. It must still work on the slimmed schema, where an
    /// `Option` no longer says `null` in its type.
    #[test]
    fn a_string_none_for_an_optional_field_still_becomes_null() {
        let args = coerce_loose_args(
            json!({ "path": "a", "limit": "None", "prompt": "null" }),
            &slimmed(),
        );
        assert_eq!(args["limit"], json!(null));
        assert_eq!(args["prompt"], json!(null));
        assert_eq!(args["path"], "a");
    }

    /// A required field never takes the word, and a field with a concrete
    /// default has its stray `null` dropped so the default applies.
    #[test]
    fn a_required_field_and_a_concrete_default_are_not_nullable() {
        let args = coerce_loose_args(json!({ "path": "None", "tags": null }), &slimmed());
        assert_eq!(args["path"], "None");
        assert!(args.get("tags").is_none(), "{args}");
    }

    /// An explicit null for an `Option` stays a null (or is dropped, which
    /// decodes the same); a number written as text is still a number.
    #[test]
    fn an_optional_number_written_as_text_is_still_a_number() {
        let args = coerce_loose_args(json!({ "path": "a", "limit": "30" }), &slimmed());
        assert_eq!(args["limit"], 30);
    }
}

#[cfg(test)]
mod args_check_tests {
    use super::{Tool, ToolDef};
    use serde_json::json;

    #[derive(serde::Deserialize)]
    struct Args {
        command: String,
        #[serde(default)]
        timeout: Option<u32>,
    }

    fn typed() -> Tool<()> {
        let def = ToolDef::new(
            "run",
            "runs",
            json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string" },
                    "timeout": { "type": ["integer", "null"] },
                },
                "required": ["command"],
            }),
        );
        Tool::typed(def, |(), args: Args| async move {
            Ok::<_, String>(format!("{}:{:?}", args.command, args.timeout))
        })
    }

    /// The check decodes as the handler does: the same message for the same
    /// arguments, and the loose literals the handler accepts pass.
    #[tokio::test]
    async fn a_typed_tool_checks_its_arguments_as_its_handler_decodes_them() {
        let tool = typed();
        assert_eq!(tool.check_args(&json!({"command": "ls"})), Ok(()));
        assert_eq!(
            tool.check_args(&json!({"command": "ls", "timeout": "None"})),
            Ok(())
        );
        for bad in [json!({}), json!({"command": 5}), json!("ls"), json!(null)] {
            let checked = tool.check_args(&bad).expect_err("does not decode");
            assert!(
                checked.starts_with("tool argument decode failed:"),
                "{checked}"
            );
            let ran = (tool.handler)((), bad.clone())
                .await
                .expect_err("the handler refuses it too");
            assert_eq!(checked, ran, "{bad}");
        }
    }

    /// A tool that decodes inside its own handler has nothing to check
    /// ahead of it: it answers `Ok` and its handler judges the call.
    #[test]
    fn a_tool_with_its_own_handler_has_no_check() {
        let def = ToolDef::new("raw", "raw", json!({"type": "object"}));
        let tool = Tool::from_def(def, |(): (), _args: serde_json::Value| async {
            Ok::<_, String>(String::new())
        });
        assert_eq!(tool.check_args(&json!(null)), Ok(()));
    }
}
