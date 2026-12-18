//! Tests of one server entry of an `mcp.json`, read alone.

use std::path::Path;

use capabilities_core::ServerNameProblem;
use serde_json::json;

use super::{entry_of, McpEntryError};

/// A name its tools' names cannot be split from is refused with the rule
/// it breaks, a value a caller matches.
#[test]
fn a_refused_server_name_says_which_rule_it_breaks() {
    let entry = json!({"type": "stdio", "command": "npx"});
    let root = Path::new("/plugin");
    let too_long = "a".repeat(65);
    for (name, problem) in [
        (too_long.as_str(), ServerNameProblem::Length),
        ("a.b", ServerNameProblem::Character),
        ("_a", ServerNameProblem::Edge),
        ("a__b", ServerNameProblem::DoubleUnderscore),
    ] {
        let refused = entry_of(name, &entry, root, root);
        assert!(
            matches!(&refused, Err(McpEntryError::ServerName(found)) if *found == problem),
            "{name:?}: {refused:?}"
        );
    }
}
