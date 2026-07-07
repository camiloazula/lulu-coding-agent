use super::Shape;

// ── statement tokenizer ──────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub(super) struct NodeRef {
    pub(super) id: String,
    pub(super) label: Vec<String>,
    pub(super) shape: Shape,
    pub(super) bare: bool,
}

pub(super) struct EdgeOp {
    pub(super) directed: bool,
    pub(super) label: Option<String>,
}

/// Split a statement into node-groups and the edge operators between them.
/// Groups hold `&`-joined node refs. Returns `None` on anything malformed.
pub(super) fn tokenize_statement(stmt: &str) -> Option<(Vec<Vec<NodeRef>>, Vec<EdgeOp>)> {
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
pub(super) fn clean_label_text(raw: &str) -> Vec<String> {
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
