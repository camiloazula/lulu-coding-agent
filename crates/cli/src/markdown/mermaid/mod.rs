//! Native renderer for the mermaid *flowchart* subset.
//!
//! `render_mermaid(body, width)` parses a mermaid fenced block, lays it out
//! as layered boxes, and returns styled box-art lines — or `None` for anything
//! it can't render (non-flowchart diagrams, parse failures, graphs too wide or
//! too large), so [`super::code_block::CodeBlockFrame::render`] falls back to
//! showing the raw code block. Pure and panic-free.
//!
//! Design (see the workflow that produced it): the transcript is committed to
//! the terminal's own scrollback and every line is re-wrapped downstream by
//! `Paragraph::wrap`, so ANY line wider than `width` would shred the box art.
//! We therefore draw only the safe parts — layered boxes plus down-stubs for
//! adjacent-rank edges — and demote everything else (cross-rank, back, and
//! labelled edges) to a dim textual edge list. A final width check returns
//! `None` if any emitted line still exceeds `width`, so a layout bug degrades
//! to the code block instead of corrupting the screen.

mod layout;
mod parse;
mod render;

use ratatui::text::Line;
use unicode_width::UnicodeWidthStr;

pub(crate) fn render_mermaid(body: &str, width: u16) -> Option<Vec<Line<'static>>> {
    let graph = parse::parse(body)?;
    let layout = layout::layout(&graph, width)?;
    let lines = render::render(&layout);
    if lines.is_empty() {
        return None;
    }
    // Defensive: never hand back a line wider than the budget — downstream
    // wrapping would break the art. Fall back to the code block instead.
    let w = width as usize;
    if lines.iter().any(|ln| line_width(ln) > w) {
        return None;
    }
    Some(lines)
}

fn line_width(line: &Line<'_>) -> usize {
    line.spans
        .iter()
        .map(|s| UnicodeWidthStr::width(s.content.as_ref()))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widths(lines: &[Line<'_>]) -> Vec<usize> {
        lines.iter().map(line_width).collect()
    }

    #[test]
    fn non_flowchart_falls_back() {
        assert!(render_mermaid("sequenceDiagram\n A->>B: hi", 80).is_none());
        assert!(render_mermaid("not a diagram at all", 80).is_none());
    }

    #[test]
    fn renders_basic_flowchart() {
        let out = render_mermaid("graph TD\n A[Start] --> B[Work] --> C[Done]", 80).unwrap();
        assert!(!out.is_empty());
        // 3 stacked single-node ranks: each is 3 box rows, plus 2 connector rows.
        let text: String = out
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.to_string()))
            .collect();
        assert!(text.contains("Start"));
        assert!(text.contains("Work"));
        assert!(text.contains("Done"));
    }

    #[test]
    fn every_line_fits_width_across_sizes() {
        let diagrams = [
            "graph TD\n A[Start] --> B{ok?}\n B -->|Yes| C[Ship]\n B -->|No| D[Debug]\n D --> A",
            "flowchart LR\n A & B --> C\n C --> D & E",
            "graph TD\n subgraph Frontend\n A[UI]-->B[State]\n end\n subgraph Backend\n C[API]\n end\n B-->C",
        ];
        for d in diagrams {
            for w in [24u16, 40, 60, 80, 120] {
                if let Some(out) = render_mermaid(d, w) {
                    for width in widths(&out) {
                        assert!(width <= w as usize, "line {width} > {w} for:\n{d}");
                    }
                }
            }
        }
    }

    #[test]
    fn deterministic() {
        let d = "graph TD\n A-->B-->C\n A-->C";
        assert_eq!(render_mermaid(d, 80), render_mermaid(d, 80));
    }

    #[test]
    fn subgraph_header_and_crossedge_listed() {
        let out = render_mermaid(
            "graph TD\n subgraph Frontend\n A[UI]-->B[State]\n end\n subgraph Backend\n C[API]\n end\n B-->C\n C-->A",
            80,
        )
        .unwrap();
        let text: String = out
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.to_string()))
            .collect();
        assert!(text.contains("Frontend"));
        assert!(text.contains("Backend"));
        assert!(text.contains("edges")); // the C-->A back-edge is demoted to the list
    }

    #[test]
    fn tiny_width_falls_back() {
        assert!(render_mermaid("graph TD\n A[hello] --> B[world]", 6).is_none());
    }
}
