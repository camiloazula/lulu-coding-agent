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

// ── statement tokenizer ──────────────────────────────────────────────────

#[derive(Debug, Clone)]
struct NodeRef {
    id: String,
    label: Vec<String>,
    shape: Shape,
    bare: bool,
}

struct EdgeOp {
    directed: bool,
    label: Option<String>,
}

/// Split a statement into node-groups and the edge operators between them.
/// Groups hold `&`-joined node refs. Returns `None` on anything malformed.
fn tokenize_statement(stmt: &str) -> Option<(Vec<Vec<NodeRef>>, Vec<EdgeOp>)> {
    let chars: Vec<char> = stmt.chars().collect();
    let n = chars.len();
    let mut i = 0;

    let mut groups: Vec<Vec<NodeRef>> = Vec::new();
    let mut ops: Vec<EdgeOp> = Vec::new();

    // A statement is: group (edge group)* .  A group is: ref (& ref)* .
    let mut cur_group: Vec<NodeRef> = Vec::new();
    cur_group.push(parse_node_ref(&chars, &mut i)?);

    loop {
        skip_ws(&chars, &mut i);
        if i >= n {
            break;
        }
        if chars[i] == '&' {
            i += 1;
            skip_ws(&chars, &mut i);
            cur_group.push(parse_node_ref(&chars, &mut i)?);
            continue;
        }
        // Otherwise an edge operator must follow.
        let op = parse_edge_op(&chars, &mut i)?;
        groups.push(std::mem::take(&mut cur_group));
        ops.push(op);
        skip_ws(&chars, &mut i);
        cur_group.push(parse_node_ref(&chars, &mut i)?);
    }
    groups.push(cur_group);

    if groups.iter().any(Vec::is_empty) {
        return None;
    }
    Some((groups, ops))
}

fn skip_ws(chars: &[char], i: &mut usize) {
    while *i < chars.len() && chars[*i].is_whitespace() {
        *i += 1;
    }
}

fn is_id_char(c: char) -> bool {
    // Deliberately excludes '-'/'.': those start edge operators, so a bare
    // `A-->B` must stop the id at `A`.
    c.is_alphanumeric() || c == '_'
}

/// Parse `id` + optional shape `[..]`/`(..)`/`{..}`/… . Quote-aware label.
fn parse_node_ref(chars: &[char], i: &mut usize) -> Option<NodeRef> {
    skip_ws(chars, i);
    let n = chars.len();
    let start = *i;
    // Id: alnum/_/-/. but must START with alnum or _ (so a stray operator
    // char doesn't read as an id).
    if *i >= n || !(chars[*i].is_alphanumeric() || chars[*i] == '_') {
        return None;
    }
    while *i < n && is_id_char(chars[*i]) {
        *i += 1;
    }
    let id: String = chars[start..*i].iter().collect();

    // Optional shape.
    let (shape, open_len, close): (Shape, usize, &str) = match remaining(chars, *i) {
        s if s.starts_with("([") => (Shape::Rounded, 2, "])"),
        s if s.starts_with("[[") => (Shape::Rect, 2, "]]"),
        s if s.starts_with("[(") => (Shape::Rounded, 2, ")]"),
        s if s.starts_with("((") => (Shape::Rounded, 2, "))"),
        s if s.starts_with("{{") => (Shape::Rect, 2, "}}"),
        s if s.starts_with("[/") || s.starts_with("[\\") => (Shape::Rect, 2, "]"),
        s if s.starts_with('[') => (Shape::Rect, 1, "]"),
        s if s.starts_with('(') => (Shape::Rounded, 1, ")"),
        s if s.starts_with('{') => (Shape::Rect, 1, "}"),
        s if s.starts_with('>') => (Shape::Rect, 1, "]"),
        _ => {
            // Bare node reference (label == id).
            return Some(NodeRef {
                label: vec![id.clone()],
                id,
                shape: Shape::Rect,
                bare: true,
            });
        }
    };

    *i += open_len;
    let inner = read_until_close(chars, i, close)?;
    let label = clean_label_text(&inner);
    let label = if label.is_empty() {
        vec![id.clone()]
    } else {
        label
    };
    Some(NodeRef {
        id,
        label,
        shape,
        bare: false,
    })
}

fn remaining(chars: &[char], i: usize) -> String {
    chars[i.min(chars.len())..].iter().collect()
}

/// Read up to (and consuming) the `close` delimiter, honoring `"…"` quotes.
fn read_until_close(chars: &[char], i: &mut usize, close: &str) -> Option<String> {
    let close: Vec<char> = close.chars().collect();
    let n = chars.len();
    let mut buf = String::new();
    let mut in_quote = false;
    while *i < n {
        if chars[*i] == '"' {
            in_quote = !in_quote;
            buf.push('"');
            *i += 1;
            continue;
        }
        if !in_quote && matches_at(chars, *i, &close) {
            *i += close.len();
            return Some(buf);
        }
        buf.push(chars[*i]);
        *i += 1;
    }
    None // unbalanced
}

fn matches_at(chars: &[char], i: usize, pat: &[char]) -> bool {
    i + pat.len() <= chars.len() && chars[i..i + pat.len()] == *pat
}

/// The arrowhead terminating a link run. Only `Arrow` (`>`) is directed;
/// `Circle` (`o`) and `Cross` (`x`) are decorations that collapse to an
/// undirected edge, and `None` is an arrowless link (`---`, `===`, `~~~`).
#[derive(Copy, Clone, PartialEq, Eq)]
enum EdgeHead {
    None,
    Arrow,
    Circle,
    Cross,
}

impl EdgeHead {
    /// Only a `>` arrowhead makes the edge directed.
    fn is_directed(self) -> bool {
        self == EdgeHead::Arrow
    }
}

/// If `chars[j]` is an arrowhead glyph, classify it and advance `j` past it;
/// otherwise leave `j` and return [`EdgeHead::None`].
fn read_arrowhead(chars: &[char], j: &mut usize) -> EdgeHead {
    let head = match chars.get(*j) {
        Some('>') => EdgeHead::Arrow,
        Some('o') => EdgeHead::Circle,
        Some('x') => EdgeHead::Cross,
        _ => return EdgeHead::None,
    };
    *j += 1;
    head
}

/// Parse an edge operator at `i` (after the left node group). Handles
/// `-->`, `---`, `-.->`, `==>`, `~~~`, optional `|label|`, and the
/// `-- label -->` mid-form. Decorations (`--o`, `--x`, `<-->`) collapse to a
/// plain directed/undirected edge. Returns `None` if no operator is present.
fn parse_edge_op(chars: &[char], i: &mut usize) -> Option<EdgeOp> {
    skip_ws(chars, i);
    let n = chars.len();
    let start = *i;

    // A leading `<` is an arrowhead on the *near* side (`<-->`), so it makes
    // the edge directed regardless of the far-side head.
    let leading_lt = *i < n && chars[*i] == '<';
    if leading_lt {
        *i += 1;
    }
    // Left run of link chars.
    let run_start = *i;
    while *i < n && matches!(chars[*i], '-' | '=' | '.' | '~') {
        *i += 1;
    }
    if *i == run_start {
        *i = start;
        return None;
    }
    let mut label: Option<String> = None;

    // The far-side arrowhead. Three mutually-exclusive forms, each of which
    // tries and backtracks internally, leaving `*i` past whatever it consumed:
    //   1. an immediate arrowhead butted onto the link run (`-->`, `--o`);
    //   2. a mid-label form (`-- label -->`), which also yields the label;
    //   3. an arrowless link (`---`, or butted against the next node `A---B`).
    let head = match read_arrowhead(chars, i) {
        EdgeHead::None if *i < n && chars[*i] == ' ' => {
            let save = *i;
            if let Some((lbl, head)) = parse_mid_label(chars, i) {
                label = Some(lbl);
                head
            } else {
                *i = save; // arrowless link (`---`, `===`, `~~~`)
                EdgeHead::None
            }
        }
        // An immediate arrowhead (`-->`, `--o`, `--x`) or an arrowless link
        // butted against the next node (`A---B`).
        head => head,
    };

    // `directed` is derived once from the two arrowhead positions.
    let directed = leading_lt || head.is_directed();

    // Trailing `|label|`.
    skip_ws(chars, i);
    if *i < n && chars[*i] == '|' {
        *i += 1;
        let lbl = read_until_close(chars, i, "|")?;
        label = Some(clean_label_text(&lbl).join(" "));
    }

    Some(EdgeOp { directed, label })
}

/// At a space after a link run, try to read `<space> label <space> <link>[>ox]`.
fn parse_mid_label(chars: &[char], i: &mut usize) -> Option<(String, EdgeHead)> {
    let n = chars.len();
    let mut j = *i;
    skip_ws(chars, &mut j);
    let label_start = j;
    // Read label chars until we hit a link char that begins the closing run.
    while j < n && !matches!(chars[j], '-' | '=' | '~') {
        // A label shouldn't contain a node-shape opener; bail if so.
        if matches!(chars[j], '[' | '{') {
            return None;
        }
        j += 1;
    }
    if j >= n || j == label_start {
        return None;
    }
    let label: String = chars[label_start..j].iter().collect();
    let label = label.trim().to_string();
    if label.is_empty() {
        return None;
    }
    // Closing link run.
    while j < n && matches!(chars[j], '-' | '=' | '.' | '~') {
        j += 1;
    }
    let head = read_arrowhead(chars, &mut j);
    *i = j;
    Some((label, head))
}

// ── label cleanup ────────────────────────────────────────────────────────

/// Strip surrounding quotes, decode common HTML entities, split on `<br>`.
fn clean_label_text(raw: &str) -> Vec<String> {
    let mut s = raw.trim().to_string();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = s[1..s.len() - 1].to_string();
    }
    let s = decode_entities(&s);
    s.split("<br>")
        .flat_map(|p| p.split("<br/>"))
        .flat_map(|p| p.split("<br />"))
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

fn decode_entities(s: &str) -> String {
    let mut out = s
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ");
    // Numeric: &#35; etc. (decimal only, common case).
    while let Some(start) = out.find("&#") {
        let Some(semi_rel) = out[start..].find(';') else {
            break;
        };
        let semi = start + semi_rel;
        let num = &out[start + 2..semi];
        let Ok(code) = num.parse::<u32>() else {
            break;
        };
        let Some(ch) = char::from_u32(code) else {
            break;
        };
        out.replace_range(start..=semi, &ch.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_flowchart() {
        assert!(parse("sequenceDiagram\n Alice->>Bob: Hi").is_none());
        assert!(parse("classDiagram\n class A").is_none());
        assert!(parse("pie\n \"a\": 1").is_none());
    }

    #[test]
    fn parses_basic_graph() {
        let g = parse("graph TD\n A[Start] --> B{Is it ok?}\n B -->|Yes| C[Ship]\n B -->|No| D[Debug]\n D --> A").unwrap();
        assert_eq!(g.nodes.len(), 4);
        let b = g.nodes.iter().find(|n| n.id == "B").unwrap();
        assert_eq!(b.label, vec!["Is it ok?".to_string()]);
        let yes = g
            .edges
            .iter()
            .find(|e| e.label.as_deref() == Some("Yes"))
            .unwrap();
        assert_eq!(g.nodes[yes.to].id, "C");
    }

    #[test]
    fn chain_and_fanout() {
        let g = parse("flowchart TD\n A & B --> C\n C -->|ok| D & E").unwrap();
        // A->C, B->C, C->D, C->E
        assert_eq!(g.edges.len(), 4);
        assert!(
            g.edges
                .iter()
                .filter(|e| e.label.as_deref() == Some("ok"))
                .count()
                == 2
        );
    }

    #[test]
    fn mid_label_form() {
        let g = parse("graph LR\n A -- yes --> B\n A -- no --- C").unwrap();
        let e = g.edges.iter().find(|e| g.nodes[e.to].id == "B").unwrap();
        assert_eq!(e.label.as_deref(), Some("yes"));
        assert!(e.directed);
        let c = g.edges.iter().find(|e| g.nodes[e.to].id == "C").unwrap();
        assert_eq!(c.label.as_deref(), Some("no"));
        assert!(!c.directed);
    }

    #[test]
    fn drops_directives_and_comments() {
        let g = parse(
            "graph TD\n %% a comment\n classDef big fill:#f00\n A-->B\n click A href \"x\"\n style B fill:#0f0",
        )
        .unwrap();
        assert_eq!(g.nodes.len(), 2);
        assert_eq!(g.edges.len(), 1);
    }

    #[test]
    fn subgraph_membership() {
        let g = parse(
            "graph TD\n subgraph Frontend\n A[UI] --> B[State]\n end\n subgraph Backend\n C[API]\n end\n B --> C",
        )
        .unwrap();
        assert_eq!(g.subgraphs.len(), 2);
        assert_eq!(g.subgraphs[0].title, "Frontend");
        assert_eq!(g.subgraphs[0].members.len(), 2);
        assert_eq!(g.subgraphs[1].title, "Backend");
    }

    #[test]
    fn quoted_and_entity_and_br_label() {
        let g = parse("graph TD\n A[\"line1<br>line2\"]\n B[\"a &amp; b &#35;\"]\n A-->B").unwrap();
        let a = g.nodes.iter().find(|n| n.id == "A").unwrap();
        assert_eq!(a.label, vec!["line1".to_string(), "line2".to_string()]);
        let b = g.nodes.iter().find(|n| n.id == "B").unwrap();
        assert_eq!(b.label, vec!["a & b #".to_string()]);
    }

    #[test]
    fn size_gate() {
        use std::fmt::Write as _;
        let mut s = String::from("graph TD\n");
        for i in 0..45 {
            let _ = writeln!(s, "N{i}[Node{i}]");
        }
        assert!(parse(&s).is_none());
    }
}
