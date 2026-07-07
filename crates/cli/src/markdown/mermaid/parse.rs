//! Hand-written scanner for the mermaid *flowchart* subset.
//!
//! Turns the body of a mermaid fenced code block into an in-memory [`Graph`].
//! Returns `None` for anything that isn't a flowchart we can lay out (other
//! diagram types, parse failures, empty graphs) so the caller falls back to
//! rendering the raw code block. Never panics.
//!
//! Scope: `graph`/`flowchart` headers; node shapes (rendered as boxes); edges
//! `-->` / `---` / `-.->` / `==>` with `|label|` or `-- label --` forms; chains
//! (`A --> B --> C`) and `&` fan-out/in; `subgraph … end` (flat); `%%` comments
//! and styling directives (parsed and dropped). A direction (TD/LR/…) is
//! accepted but everything lays out top-down in v1.

/// Node outline. Most shapes collapse to a rectangle; round/stadium/circle get
/// a rounded-corner hint since true diamonds/cylinders aren't expressible in
/// box-drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Rect,
    Rounded,
}

#[derive(Debug, Clone)]
pub(super) struct Node {
    pub(super) id: String,
    /// Label rows (split on `<br>`). At least one row.
    pub(super) label: Vec<String>,
    pub(super) shape: Shape,
    /// `true` until a shaped declaration gives it a real label (so a later
    /// `A[Real]` overrides the bare `A` first seen on an edge).
    bare: bool,
}

#[derive(Debug, Clone)]
pub(super) struct Edge {
    pub(super) from: usize,
    pub(super) to: usize,
    pub(super) label: Option<String>,
    pub(super) directed: bool,
}

#[derive(Debug, Clone)]
pub(super) struct Subgraph {
    pub(super) title: String,
    pub(super) members: Vec<usize>,
}

#[derive(Debug, Clone)]
pub(super) struct Graph {
    pub(super) nodes: Vec<Node>,
    pub(super) edges: Vec<Edge>,
    pub(super) subgraphs: Vec<Subgraph>,
}

/// Size ceilings: above these we bail to the raw code block rather than emit a
/// wall of boxes.
const MAX_NODES: usize = 40;
const MAX_EDGES: usize = 60;

pub(super) fn parse(body: &str) -> Option<Graph> {
    let mut p = Parser {
        nodes: Vec::new(),
        index: std::collections::HashMap::new(),
        edges: Vec::new(),
        subgraphs: Vec::new(),
        subgraph_stack: Vec::new(),
    };

    let mut lines = body.lines().map(str::trim).filter(|l| !l.is_empty());

    // Header gate: first meaningful line must declare a flowchart.
    let header = lines.next()?;
    if !is_flowchart_header(header) {
        return None;
    }

    for raw in lines {
        // A single line may carry several `;`-separated statements.
        for stmt in split_top_level_semicolons(raw) {
            let stmt = stmt.trim();
            if stmt.is_empty() || is_droppable(stmt) {
                continue;
            }
            if let Some(rest) = stmt.strip_prefix("subgraph") {
                // `subgraph` must be a whole word.
                if rest.is_empty() || rest.starts_with(|c: char| c.is_whitespace()) {
                    p.open_subgraph(rest.trim());
                    continue;
                }
            }
            if stmt == "end" {
                p.close_subgraph();
                continue;
            }
            // `direction LR` inside a subgraph — accepted and ignored.
            if stmt.starts_with("direction ") {
                continue;
            }
            p.statement(stmt)?;
        }
    }

    if p.nodes.is_empty() || p.nodes.len() > MAX_NODES || p.edges.len() > MAX_EDGES {
        return None;
    }

    Some(Graph {
        nodes: p.nodes,
        edges: p.edges,
        subgraphs: p.subgraphs,
    })
}

fn is_flowchart_header(line: &str) -> bool {
    // `graph TD`, `flowchart LR`, `flowchart-elk TB`, etc. Any direction token
    // is accepted (all laid out top-down in v1); only the keyword gates.
    let Some(kw) = line.split_whitespace().next() else {
        return false;
    };
    let kw = kw.split(';').next().unwrap_or(kw);
    matches!(kw, "graph" | "flowchart" | "flowchart-elk")
}

/// Lines that contribute styling/metadata only — parsed and dropped.
fn is_droppable(stmt: &str) -> bool {
    if stmt.starts_with("%%") {
        return true;
    }
    for kw in [
        "classDef ",
        "class ",
        "style ",
        "linkStyle ",
        "click ",
        "accTitle",
        "accDescr",
    ] {
        if stmt.starts_with(kw) {
            return true;
        }
    }
    false
}

/// Split on `;` that are not inside brackets or quotes.
fn split_top_level_semicolons(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    let mut in_quote = false;
    for c in line.chars() {
        match c {
            '"' => {
                in_quote = !in_quote;
                cur.push(c);
            }
            '[' | '(' | '{' if !in_quote => {
                depth += 1;
                cur.push(c);
            }
            ']' | ')' | '}' if !in_quote => {
                depth -= 1;
                cur.push(c);
            }
            ';' if !in_quote && depth <= 0 => {
                out.push(std::mem::take(&mut cur));
            }
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

struct Parser {
    nodes: Vec<Node>,
    index: std::collections::HashMap<String, usize>,
    edges: Vec<Edge>,
    subgraphs: Vec<Subgraph>,
    subgraph_stack: Vec<usize>,
}

impl Parser {
    fn open_subgraph(&mut self, header: &str) {
        // `subgraph Title` or `subgraph id[Title]` — keep it simple: strip a
        // trailing `[...]`/`(...)` label, else use the raw header (or a blank).
        let title = subgraph_title(header);
        let idx = self.subgraphs.len();
        self.subgraphs.push(Subgraph {
            title,
            members: Vec::new(),
        });
        self.subgraph_stack.push(idx);
    }

    fn close_subgraph(&mut self) {
        self.subgraph_stack.pop();
    }

    /// Intern a node id; create it (bare) if new. Returns its index.
    fn intern(&mut self, id: &str) -> usize {
        if let Some(&i) = self.index.get(id) {
            return i;
        }
        let i = self.nodes.len();
        self.index.insert(id.to_string(), i);
        self.nodes.push(Node {
            id: id.to_string(),
            label: vec![id.to_string()],
            shape: Shape::Rect,
            bare: true,
        });
        // Record subgraph membership on first sight.
        if let Some(&sg) = self.subgraph_stack.last() {
            self.subgraphs[sg].members.push(i);
        }
        i
    }

    /// Apply a parsed node reference: intern + upgrade label/shape if shaped.
    fn apply_ref(&mut self, r: NodeRef) -> usize {
        let i = self.intern(&r.id);
        if !r.bare {
            let n = &mut self.nodes[i];
            n.label = r.label;
            n.shape = r.shape;
            n.bare = false;
        }
        i
    }

    fn add_edge(&mut self, from: usize, to: usize, op: &EdgeOp) {
        self.edges.push(Edge {
            from,
            to,
            label: op.label.clone(),
            directed: op.directed,
        });
    }

    /// Parse one statement: a chain of node-groups joined by edge operators.
    fn statement(&mut self, stmt: &str) -> Option<()> {
        let (groups, ops) = tokenize_statement(stmt)?;
        // Intern every group's nodes.
        let group_idx: Vec<Vec<usize>> = groups
            .into_iter()
            .map(|g| g.into_iter().map(|r| self.apply_ref(r)).collect())
            .collect();
        // Connect consecutive groups (cartesian product) with the op between.
        for (k, op) in ops.iter().enumerate() {
            let (a, b) = (&group_idx[k], &group_idx[k + 1]);
            for &from in a {
                for &to in b {
                    self.add_edge(from, to, op);
                }
            }
        }
        Some(())
    }
}

fn subgraph_title(header: &str) -> String {
    let header = header.trim();
    if header.is_empty() {
        return String::new();
    }
    // `id[Title]` / `id["Title"]` → Title; otherwise the header text itself.
    if let Some(open) = header.find(['[', '(']) {
        let inner = &header[open + 1..];
        let inner = inner.trim_end_matches([']', ')']);
        return clean_label_text(inner).join(" ");
    }
    clean_label_text(header).join(" ")
}

mod tokenize;

use tokenize::{clean_label_text, tokenize_statement, EdgeOp, NodeRef};

#[cfg(test)]
mod tests;
