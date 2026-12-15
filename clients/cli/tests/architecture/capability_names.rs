//! Sixth rule: a capability's type is named from its id, so the name a
//! config file writes and the name the code writes say the same. A
//! capability that fills a slot and whose id is `<slot>-<impl>` is
//! `<Impl><Slot>` (`io-local` is `LocalIo`); any other id is
//! `<Id>Capability` (`tool-search` is `ToolSearchCapability`). The id is
//! read where the capability gives it: `Capability::name` returns `ID` (or
//! `crate::ID`), and `src/lib.rs` declares `pub const ID` as a string or as
//! a path to another crate's string constant. What cannot be read so fails.
//! The type follows the id, never the other way: the id is in people's
//! config files.

use syn::visit::{self, Visit};
use syn::{Expr, ExprCall, ImplItem, Item, Lit, Stmt, Type};

use super::*;

/// Capabilities named before the rule, each `(id, type)`. The list only
/// shrinks: phase 8 renames `WebFetchCapability` to `DirectWebFetch` and
/// empties it.
const NAMED_BEFORE_THE_RULE: &[(&str, &str)] = &[("web-fetch-direct", "WebFetchCapability")];

/// What a capability crate says of itself: its id, the type that
/// implements `Capability`, and the slot it fills, if any.
#[derive(Debug, PartialEq)]
struct Named {
    id: String,
    type_name: String,
    slot: Option<String>,
}

#[test]
fn a_capability_type_is_named_from_its_id() {
    let workspace = load_workspace();
    let mut violations = Vec::new();
    let mut exceptions_seen = BTreeSet::new();
    for package in workspace
        .packages
        .iter()
        .filter(|package| package.folder == Some(Folder::Capabilities))
    {
        let dir = workspace.root.join(&package.dir);
        let read = |path: &Path| fs::read_to_string(path).map_err(|error| error.to_string());
        let resolve = |path: &[String]| resolve_constant(&workspace, path);
        let named = read(&dir.join("src/lib.rs")).and_then(|lib| {
            read(&dir.join("src/capability.rs"))
                .and_then(|capability| read_named(&lib, &capability, &resolve))
        });
        match named {
            Ok(named) => {
                let pair = (named.id.as_str(), named.type_name.as_str());
                if NAMED_BEFORE_THE_RULE.contains(&pair) {
                    exceptions_seen.insert(pair.0.to_owned());
                } else if let Some(fault) = misnamed(&named) {
                    violations.push(format!("`{}` (capabilities/): {fault}", package.name));
                }
            }
            Err(why) => violations.push(format!(
                "`{}` (capabilities/): its id and type cannot be read: {why}",
                package.name
            )),
        }
    }
    for (id, type_name) in NAMED_BEFORE_THE_RULE {
        if !exceptions_seen.contains(*id) {
            violations.push(format!(
                "`{id}` is no longer `{type_name}`: remove it from NAMED_BEFORE_THE_RULE"
            ));
        }
    }
    assert!(violations.is_empty(), "{}", violations.join("\n"));
}

/// Why `named`'s type is not the one its id gives, or `None`.
fn misnamed(named: &Named) -> Option<String> {
    let expected = type_for(&named.id, named.slot.as_deref());
    (expected != named.type_name).then(|| {
        format!(
            "the capability `{}` is `{}`; its id names it `{expected}`",
            named.id, named.type_name
        )
    })
}

/// The type an id names: `<Impl><Slot>` for `<slot>-<impl>` in a slot,
/// else `<Id>Capability`.
fn type_for(id: &str, slot: Option<&str>) -> String {
    let in_slot = slot.and_then(|slot| {
        id.strip_prefix(slot)
            .and_then(|rest| rest.strip_prefix('-'))
            .map(|implementation| format!("{}{}", camel(implementation), camel(slot)))
    });
    in_slot.unwrap_or_else(|| format!("{}Capability", camel(id)))
}

/// `web-fetch` as `WebFetch`.
fn camel(words: &str) -> String {
    words
        .split('-')
        .map(|word| {
            let mut letters = word.chars();
            letters.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(letters).collect()
            })
        })
        .collect()
}

/// A crate's id and type from its `lib.rs` and `capability.rs`; `resolve`
/// gives the string of a constant another crate declares, by its path.
fn read_named(
    lib: &str,
    capability: &str,
    resolve: &dyn Fn(&[String]) -> Result<String, String>,
) -> Result<Named, String> {
    let lib = syn::parse_file(lib).map_err(|error| format!("src/lib.rs: {error}"))?;
    let id = match string_constant(&lib.items, "ID") {
        Some(Expr::Lit(literal)) => match &literal.lit {
            Lit::Str(text) => text.value(),
            _ => return Err("`ID` is not a string".into()),
        },
        Some(Expr::Path(path)) => {
            let segments: Vec<String> = path
                .path
                .segments
                .iter()
                .map(|segment| segment.ident.to_string())
                .collect();
            resolve(&segments)?
        }
        _ => return Err("src/lib.rs declares no `pub const ID`".into()),
    };
    let capability =
        syn::parse_file(capability).map_err(|error| format!("src/capability.rs: {error}"))?;
    let implementation = capability
        .items
        .iter()
        .find_map(|item| match item {
            Item::Impl(item)
                if item.trait_.as_ref().is_some_and(|(_, path, _)| {
                    path.segments
                        .last()
                        .is_some_and(|last| last.ident == "Capability")
                }) =>
            {
                Some(item)
            }
            _ => None,
        })
        .ok_or("src/capability.rs has no `impl Capability`")?;
    let Type::Path(self_type) = &*implementation.self_ty else {
        return Err("`impl Capability` is not for a named type".into());
    };
    let type_name = self_type
        .path
        .segments
        .last()
        .map(|last| last.ident.to_string())
        .ok_or("`impl Capability` is not for a named type")?;
    let method = |name: &str| {
        implementation.items.iter().find_map(|item| match item {
            ImplItem::Fn(method) if method.sig.ident == name => Some(method),
            _ => None,
        })
    };
    let gives_id = method("name").is_some_and(|name| match name.block.stmts.as_slice() {
        [Stmt::Expr(Expr::Path(path), None)] => {
            let written: Vec<String> = path
                .path
                .segments
                .iter()
                .map(|segment| segment.ident.to_string())
                .collect();
            written == ["ID"] || written == ["crate", "ID"]
        }
        _ => false,
    });
    if !gives_id {
        return Err("`Capability::name` does not return `ID`".into());
    }
    let slot = method("kind").and_then(|kind| {
        let mut found = SlotCall(None);
        found.visit_block(&kind.block);
        found.0
    });
    Ok(Named {
        id,
        type_name,
        slot,
    })
}

/// The value of the constant `name` among `items`.
fn string_constant<'a>(items: &'a [Item], name: &str) -> Option<&'a Expr> {
    items.iter().find_map(|item| match item {
        Item::Const(constant) if constant.ident == name => Some(&*constant.expr),
        _ => None,
    })
}

/// The `"name"` of the first `Slot("name")` call a walk passes.
struct SlotCall(Option<String>);

impl<'ast> Visit<'ast> for SlotCall {
    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        let named_slot = matches!(&*call.func, Expr::Path(path)
            if path.path.segments.last().is_some_and(|last| last.ident == "Slot"));
        let mut arguments = call.args.iter();
        if let (Some(Expr::Lit(literal)), None) = (arguments.next(), arguments.next()) {
            if let (Lit::Str(text), true, None) = (&literal.lit, named_slot, &self.0) {
                self.0 = Some(text.value());
            }
        }
        visit::visit_expr_call(self, call);
    }
}

/// The string a workspace crate's constant holds, by its path
/// (`capabilities_core::sandbox::CAPABILITY`): the crate's `src/` file of
/// the module, and the constant's string literal there.
fn resolve_constant(workspace: &Workspace, path: &[String]) -> Result<String, String> {
    let written = path.join("::");
    let [krate, modules @ .., constant] = path else {
        return Err(format!("`{written}` is not a path to a constant"));
    };
    let package = workspace
        .packages
        .iter()
        .find(|package| package.name.replace('-', "_") == *krate)
        .ok_or_else(|| format!("`{written}`: no workspace crate `{krate}`"))?;
    let src = workspace.root.join(&package.dir).join("src");
    let file = if modules.is_empty() {
        src.join("lib.rs")
    } else {
        let module = modules.join("/");
        let flat = src.join(format!("{module}.rs"));
        if flat.is_file() {
            flat
        } else {
            src.join(module).join("mod.rs")
        }
    };
    let text = fs::read_to_string(&file).map_err(|error| format!("`{written}`: {error}"))?;
    let parsed = syn::parse_file(&text).map_err(|error| format!("`{written}`: {error}"))?;
    match string_constant(&parsed.items, constant) {
        Some(Expr::Lit(literal)) => match &literal.lit {
            Lit::Str(text) => Ok(text.value()),
            _ => Err(format!("`{written}` is not a string")),
        },
        _ => Err(format!("`{written}` is not a string constant")),
    }
}

#[test]
fn a_type_named_from_its_id_passes_and_another_fails() {
    let unresolved = |path: &[String]| Err(format!("`{}` cannot be read", path.join("::")));
    let named = |lib: &str, capability: &str| read_named(lib, capability, &unresolved);
    let lib = |id: &str| format!("pub const ID: &str = \"{id}\";");
    let capability = |name: &str, kind: &str| {
        format!(
            "impl Capability for {name} {{ fn name(&self) -> &str {{ crate::ID }} \
             fn kind(&self) -> CapabilityKind {{ {kind} }} }}"
        )
    };
    let slot = |name: &str| format!("CapabilityKind::Slot(\"{name}\")");
    let fault = |id: &str, name: &str, kind: &str| {
        misnamed(&named(&lib(id), &capability(name, kind)).expect("a planted crate"))
    };
    assert_eq!(fault("io-local", "LocalIo", &slot("io")), None);
    assert_eq!(
        fault("code", "CodeCapability", "CapabilityKind::Open"),
        None
    );
    assert_eq!(
        fault(
            "tool-search",
            "ToolSearchCapability",
            "CapabilityKind::Open"
        ),
        None
    );
    assert_eq!(
        fault("permission", "PermissionCapability", &slot("approval")),
        None
    );
    assert_eq!(
        fault("web-fetch-direct", "WebFetchCapability", &slot("web-fetch")),
        Some(
            "the capability `web-fetch-direct` is `WebFetchCapability`; its id names it \
             `DirectWebFetch`"
                .to_owned()
        )
    );
    assert_eq!(
        fault("io-local", "LocalIoCapability", "CapabilityKind::Open"),
        Some(
            "the capability `io-local` is `LocalIoCapability`; its id names it \
             `IoLocalCapability`"
                .to_owned()
        )
    );
    // An id that is a path is resolved; one that cannot be, an id given
    // another way, and a crate with no id cannot be read.
    let resolved = read_named(
        "pub const ID: &str = core::sandbox::CAPABILITY;",
        &capability("LocalIo", &slot("io")),
        &|_| Ok("io-local".to_owned()),
    );
    assert_eq!(misnamed(&resolved.expect("a planted crate")), None);
    let path_id = "pub const ID: &str = core::sandbox::CAPABILITY;";
    assert!(named(path_id, &capability("LocalIo", &slot("io"))).is_err());
    let literal_name = "impl Capability for CodeCapability { fn name(&self) -> &str { \"code\" } }";
    assert!(named(&lib("code"), literal_name).is_err());
    assert!(named("", &capability("CodeCapability", "CapabilityKind::Open")).is_err());
}
