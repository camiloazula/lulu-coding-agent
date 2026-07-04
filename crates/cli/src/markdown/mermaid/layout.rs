//! Pure, deterministic layout: assign nodes to ranks (layers), order within a
//! rank to reduce crossings, and place boxes left-to-right so every rank fits
//! inside the working width. Emits no glyphs — that's [`super::render`].
//!
//! Returns `None` when the graph can't be made to fit (a single minimum box
//! wider than the terminal), so the caller falls back to the code block.

use unicode_width::UnicodeWidthStr;

use super::parse::{Graph, Shape};

/// Horizontal gap between boxes in a rank.
const GAP: usize = 3;
/// Per-box chrome: `│ ` + label + ` │`.
const BOX_CHROME: usize = 4;
/// Don't render wider than this even on very wide terminals.
const MAX_WORKING: usize = 140;

pub(super) struct Placed {
    pub(super) x: usize,
    pub(super) box_w: usize,
    pub(super) center: usize,
    pub(super) label_rows: Vec<String>,
    pub(super) rounded: bool,
    /// Has an edge from the immediately-preceding rank (drawn as a stub above).
    pub(super) has_incoming: bool,
    pub(super) incoming_directed: bool,
}

pub(super) struct RankRow {
    /// Subgraph titles to print as dim section rules above this rank.
    pub(super) headers: Vec<String>,
    pub(super) boxes: Vec<Placed>,
}

pub(super) struct LegendEdge {
    pub(super) from: String,
    pub(super) to: String,
    pub(super) label: Option<String>,
    pub(super) directed: bool,
}

pub(super) struct Layout {
    pub(super) rows: Vec<RankRow>,
    pub(super) legend: Vec<LegendEdge>,
    pub(super) working: usize,
}

pub(super) fn layout(g: &Graph, width: u16) -> Option<Layout> {
    let working = (width as usize).min(MAX_WORKING);
    if working < 10 {
        return None;
    }
    let n = g.nodes.len();

    // 1. Classify back-edges (DFS) so cycles don't blow up the ranking.
    let back = back_edges(g);

    // 2. Longest-path ranks over the forward DAG.
    let rank = rank_nodes(g, &back, n);
    let max_rank = *rank.iter().max().unwrap_or(&0);

    // 3. Bucket nodes by rank.
    let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); max_rank + 1];
    for (i, &r) in rank.iter().enumerate() {
        buckets[r].push(i);
    }

    // 4. Order within each rank by barycenter of parents (one top-down pass),
    //    declaration-order as the stable tiebreak.
    order_within_ranks(g, &back, &rank, &mut buckets);

    // 5. Uniform label cap derived from the widest rank, so every rank fits.
    let widest = buckets.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let chrome_total = widest * BOX_CHROME + widest.saturating_sub(1) * GAP;
    let avail = working.checked_sub(chrome_total)?;
    if avail < widest {
        return None; // can't give every box even 1 column
    }
    let label_cap = (avail / widest).max(3);

    // 6. Size + place boxes per rank; build Placed.
    let mut placed: Vec<Option<Placed>> = (0..n).map(|_| None).collect();
    for bucket in &buckets {
        let sized: Vec<(usize, Vec<String>, usize)> = bucket
            .iter()
            .map(|&idx| {
                let rows = cap_label(&g.nodes[idx].label, label_cap);
                let content = rows.iter().map(|r| disp_w(r)).max().unwrap_or(1).max(1);
                (idx, rows, content + BOX_CHROME)
            })
            .collect();
        let total: usize =
            sized.iter().map(|(_, _, w)| *w).sum::<usize>() + sized.len().saturating_sub(1) * GAP;
        if total > working {
            return None; // shouldn't happen after the cap, but stay safe
        }
        let mut x = (working - total) / 2;
        for (idx, rows, box_w) in sized {
            let rounded = matches!(g.nodes[idx].shape, Shape::Rounded);
            placed[idx] = Some(Placed {
                x,
                box_w,
                center: x + box_w / 2,
                label_rows: rows,
                rounded,
                has_incoming: false,
                incoming_directed: false,
            });
            x += box_w + GAP;
        }
    }

    // 7. Classify edges: adjacent forward edges become drawn stubs (+ legend
    //    only if they carry a label); everything else goes to the legend.
    let mut legend: Vec<LegendEdge> = Vec::new();
    for (ei, e) in g.edges.iter().enumerate() {
        let adjacent = !back[ei] && rank[e.to] == rank[e.from] + 1;
        if adjacent {
            if let Some(p) = placed[e.to].as_mut() {
                p.has_incoming = true;
                p.incoming_directed |= e.directed;
            }
            if e.label.is_none() {
                continue; // fully conveyed by the stub
            }
        }
        legend.push(LegendEdge {
            from: node_name(g, e.from),
            to: node_name(g, e.to),
            label: e.label.clone(),
            directed: e.directed,
        });
    }

    // 8. Subgraph section headers: attach each to the first rank holding a member.
    let mut headers_by_rank: Vec<Vec<String>> = vec![Vec::new(); max_rank + 1];
    for sg in &g.subgraphs {
        if sg.title.is_empty() || sg.members.is_empty() {
            continue;
        }
        if let Some(min_r) = sg.members.iter().map(|&m| rank[m]).min() {
            headers_by_rank[min_r].push(sg.title.clone());
        }
    }

    // 9. Assemble rows top-down. (Direction variants — BT/LR/RL — render as TD
    //    in v1 so the down-pointing connector stubs always read correctly.)
    let mut rows = Vec::new();
    for r in 0..=max_rank {
        let boxes: Vec<Placed> = buckets[r]
            .iter()
            .filter_map(|&idx| placed[idx].take())
            .collect();
        rows.push(RankRow {
            headers: std::mem::take(&mut headers_by_rank[r]),
            boxes,
        });
    }

    Some(Layout {
        rows,
        legend,
        working,
    })
}

fn node_name(g: &Graph, i: usize) -> String {
    g.nodes[i]
        .label
        .first()
        .cloned()
        .unwrap_or_else(|| g.nodes[i].id.clone())
}

fn disp_w(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

/// Cap each label row to `cap` display columns, appending `…` when cut.
fn cap_label(rows: &[String], cap: usize) -> Vec<String> {
    rows.iter().map(|r| ellipsize(r, cap)).collect()
}

fn ellipsize(s: &str, cap: usize) -> String {
    if disp_w(s) <= cap {
        return s.to_string();
    }
    if cap == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut w = 0;
    for ch in s.chars() {
        let cw = UnicodeWidthStr::width(ch.to_string().as_str());
        if w + cw > cap.saturating_sub(1) {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push('…');
    out
}

/// DFS back-edge classification (an edge to a node currently on the DFS stack).
fn back_edges(g: &Graph) -> Vec<bool> {
    let n = g.nodes.len();
    let mut out: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n]; // (edge_idx, to)
    for (ei, e) in g.edges.iter().enumerate() {
        out[e.from].push((ei, e.to));
    }
    let mut state = vec![0u8; n]; // 0 = unseen, 1 = on stack, 2 = done
    let mut is_back = vec![false; g.edges.len()];
    // Iterative DFS to avoid recursion limits.
    for start in 0..n {
        if state[start] != 0 {
            continue;
        }
        let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
        state[start] = 1;
        while let Some(&(u, ei)) = stack.last() {
            if ei < out[u].len() {
                if let Some(top) = stack.last_mut() {
                    top.1 += 1;
                }
                let (edge_idx, v) = out[u][ei];
                match state[v] {
                    1 => is_back[edge_idx] = true, // v on stack → back-edge
                    0 => {
                        state[v] = 1;
                        stack.push((v, 0));
                    }
                    _ => {}
                }
            } else {
                state[u] = 2;
                stack.pop();
            }
        }
    }
    is_back
}

/// Longest-path layering over the forward (non-back) edges.
fn rank_nodes(g: &Graph, back: &[bool], n: usize) -> Vec<usize> {
    let mut indeg = vec![0usize; n];
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (ei, e) in g.edges.iter().enumerate() {
        if back[ei] || e.from == e.to {
            continue;
        }
        adj[e.from].push(e.to);
        indeg[e.to] += 1;
    }
    let mut rank = vec![0usize; n];
    let mut queue: std::collections::VecDeque<usize> = (0..n).filter(|&i| indeg[i] == 0).collect();
    let mut processed = 0usize;
    while let Some(u) = queue.pop_front() {
        processed += 1;
        for &v in &adj[u] {
            if rank[v] < rank[u] + 1 {
                rank[v] = rank[u] + 1;
            }
            indeg[v] -= 1;
            if indeg[v] == 0 {
                queue.push_back(v);
            }
        }
    }
    // Any nodes left (residual cycles the DFS didn't fully break) keep rank 0.
    let _ = processed;
    rank
}

/// One top-down barycenter pass: order each rank by the mean position of its
/// parents in the previous rank; ties keep declaration (node-index) order.
fn order_within_ranks(g: &Graph, back: &[bool], rank: &[usize], buckets: &mut [Vec<usize>]) {
    let n = g.nodes.len();
    let mut parents: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (ei, e) in g.edges.iter().enumerate() {
        if back[ei] || e.from == e.to {
            continue;
        }
        if rank[e.to] == rank[e.from] + 1 {
            parents[e.to].push(e.from);
        }
    }
    let mut pos: Vec<usize> = vec![0; n];
    for (r, bucket) in buckets.iter().enumerate() {
        for (k, &idx) in bucket.iter().enumerate() {
            pos[idx] = if r == 0 { idx } else { k };
        }
    }
    // `r` indexes `buckets` for both read and write across order-dependent
    // passes (each rank's order feeds the next), so a range loop is the clear form.
    #[allow(clippy::needless_range_loop)]
    for r in 1..buckets.len() {
        let mut keyed: Vec<(f64, usize, usize)> = buckets[r]
            .iter()
            .enumerate()
            .map(|(decl, &idx)| {
                let ps = &parents[idx];
                let bary = if ps.is_empty() {
                    decl as f64
                } else {
                    ps.iter().map(|&p| pos[p] as f64).sum::<f64>() / ps.len() as f64
                };
                (bary, decl, idx)
            })
            .collect();
        keyed.sort_by(|a, b| {
            a.0.partial_cmp(&b.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.1.cmp(&b.1))
        });
        buckets[r] = keyed.iter().map(|&(_, _, idx)| idx).collect();
        for (k, &idx) in buckets[r].iter().enumerate() {
            pos[idx] = k;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::parse::parse;
    use super::*;

    #[test]
    fn linear_chain_ranks_in_order() {
        let g = parse("graph TD\n A-->B-->C").unwrap();
        let l = layout(&g, 60).unwrap();
        assert_eq!(l.rows.len(), 3);
        assert_eq!(l.rows[0].boxes.len(), 1);
        // B and C have incoming adjacent stubs.
        assert!(l.rows[1].boxes[0].has_incoming);
    }

    #[test]
    fn back_edge_goes_to_legend_not_rank() {
        let g = parse("graph TD\n A-->B-->C\n C-->A").unwrap();
        let l = layout(&g, 60).unwrap();
        // A->B and B->C are unlabeled adjacent → no legend; C->A is a back-edge → legend.
        assert_eq!(l.legend.len(), 1);
        assert_eq!(l.legend[0].from, "C");
        assert_eq!(l.legend[0].to, "A");
    }

    #[test]
    fn labeled_adjacent_edge_appears_in_legend() {
        let g = parse("graph TD\n A -->|go| B").unwrap();
        let l = layout(&g, 60).unwrap();
        assert!(l.rows[1].boxes[0].has_incoming);
        assert_eq!(l.legend.len(), 1);
        assert_eq!(l.legend[0].label.as_deref(), Some("go"));
    }

    #[test]
    fn narrow_width_bails() {
        let g = parse("graph TD\n A[a very long label here] --> B[another long one]").unwrap();
        assert!(layout(&g, 6).is_none());
    }
}
