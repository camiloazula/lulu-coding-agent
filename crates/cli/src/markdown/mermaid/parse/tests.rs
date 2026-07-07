use super::*;

#[test]
fn rejects_non_flowchart() {
    assert!(parse("sequenceDiagram\n Alice->>Bob: Hi").is_none());
    assert!(parse("classDiagram\n class A").is_none());
    assert!(parse("pie\n \"a\": 1").is_none());
}

#[test]
fn parses_basic_graph() {
    let g = parse(
        "graph TD\n A[Start] --> B{Is it ok?}\n B -->|Yes| C[Ship]\n B -->|No| D[Debug]\n D --> A",
    )
    .unwrap();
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
