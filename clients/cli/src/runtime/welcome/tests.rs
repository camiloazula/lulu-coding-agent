//! The welcome block's facts and rows (§9.16).
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::sync::Arc;

use super::*;
use crate::theme::{with_theme, Theme};

use super::{
    beside_neuron, beside_neuron_in, NEURON_TERMINAL_APP_TEXT_NO_COLOR, NEURON_TEXT,
    NEURON_TEXT_NO_COLOR,
};

fn text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>()
        .trim_end()
        .to_string()
}

fn sample() -> Welcome {
    Welcome::sample()
}

/// With half blocks, at a width where the tagline fits: the 15-column neuron
/// in the gutter, four blank columns, then three detail rows from the top of
/// the neuron: who this is, the folder, the facts; the neuron's fourth row
/// stands alone.
#[test]
fn the_block_has_three_rows_beside_the_neuron_and_its_fourth_row_alone() {
    let lines: Vec<String> = sample().lines(120).iter().map(text).collect();
    assert_eq!(
        lines,
        [
            String::new(),
            beside_neuron(0, "lulu  0.1.0  ·  coding agent for local LLMs"),
            beside_neuron(1, "~/Development/lulu-coding-agent"),
            beside_neuron(2, "main  ·  Rust  ·  CLAUDE.md"),
            beside_neuron(3, ""),
            String::new(),
        ]
    );
}

/// The tagline is on the identity row only when the whole row fits the
/// room the details have, and never cut: with the neuron the room is the
/// width less 23, so 66 columns is the narrowest that shows it whole.
#[test]
fn the_tagline_shows_only_when_the_whole_row_fits() {
    let rows = |width: usize| -> Vec<String> { sample().lines(width).iter().map(text).collect() };
    let whole = "lulu  0.1.0  ·  coding agent for local LLMs";
    assert_eq!(whole.chars().count(), 43);
    assert_eq!(rows(66)[1], beside_neuron(0, whole));
    assert_eq!(rows(65)[1], beside_neuron(0, "lulu  0.1.0"));
    assert_eq!(rows(80), rows(120));
    assert_eq!(rows(100), rows(120));
    assert_eq!(
        rows(50),
        [
            String::new(),
            beside_neuron(0, "lulu  0.1.0"),
            beside_neuron(1, "…/lulu-coding-agent"),
            beside_neuron(2, "main  ·  Rust  ·  CLAUDE.md"),
            beside_neuron(3, ""),
            String::new(),
        ]
    );
}

/// At no width, with or without the neuron, is the tagline cut: the identity
/// row either ends with the whole tagline or has none of it.
#[test]
fn no_width_draws_a_cut_tagline() {
    for welcome in both_neurons() {
        for width in 14..=200 {
            let lines: Vec<String> = welcome.lines(width).iter().map(text).collect();
            let identity = &lines[1];
            let terminal_app = welcome.terminal_app;
            assert!(
                !identity.contains('·') || identity.ends_with(agent::present::TAGLINE),
                "terminal_app={terminal_app} {width}: {identity}"
            );
            assert!(
                !identity.contains("coding") || identity.ends_with(agent::present::TAGLINE),
                "terminal_app={terminal_app} {width}: {identity}"
            );
        }
    }
}

/// The welcome with each neuron: the ordinary one and Terminal.app's.
fn both_neurons() -> [Welcome; 2] {
    [
        sample(),
        Welcome {
            terminal_app: true,
            ..sample()
        },
    ]
}

/// The facts row: the branch in `text`, then the languages and the guide in
/// `hint`, joined by `  ·  ` in `hint`; a part that is missing is left out
/// with its separator, and with none there is no row.
#[test]
fn the_facts_row_leaves_out_what_is_missing() {
    let t = theme();
    let case = |branch: Option<&str>, languages: &[&str], guide: &[&str]| {
        let welcome = Welcome {
            branch: branch.map(str::to_string),
            languages: languages.iter().map(ToString::to_string).collect(),
            guide: guide.iter().map(ToString::to_string).collect(),
            ..sample()
        };
        welcome.lines(120)
    };
    // The row's text after the neuron's 15 columns and the gap.
    let facts = |lines: &[Line<'static>]| text(&lines[3]).chars().skip(21).collect::<String>();
    let all = case(Some("main"), &["Rust"], &["CLAUDE.md"]);
    assert_eq!(facts(&all), "main  ·  Rust  ·  CLAUDE.md");
    assert_eq!(
        facts(&case(None, &["Rust"], &["CLAUDE.md"])),
        "Rust  ·  CLAUDE.md"
    );
    assert_eq!(
        facts(&case(Some("main"), &[], &["CLAUDE.md"])),
        "main  ·  CLAUDE.md"
    );
    assert_eq!(facts(&case(Some("main"), &["Rust"], &[])), "main  ·  Rust");
    assert_eq!(facts(&case(Some("main"), &[], &[])), "main");
    assert_eq!(facts(&case(None, &["Rust", "Json"], &[])), "Rust, Json");
    assert_eq!(facts(&case(None, &[], &["CLAUDE.md"])), "CLAUDE.md");
    // None: no third row, the neuron's third row has nothing beside it.
    let none = case(None, &[], &[]);
    assert_eq!(none.len(), 6);
    assert_eq!(text(&none[3]), beside_neuron(2, ""));
    assert_eq!(
        text(&none[2]),
        beside_neuron(1, "~/Development/lulu-coding-agent")
    );
    // The colours: the branch `text`, the rest `hint`, the separators `hint`.
    let spans = &all[3].spans;
    let colour = |content: &str| {
        spans
            .iter()
            .find(|span| span.content == content)
            .unwrap_or_else(|| panic!("no {content:?}"))
            .style
            .fg
    };
    assert_eq!(colour("main"), Some(t.text));
    assert_eq!(colour("Rust"), Some(t.hint));
    assert_eq!(colour("CLAUDE.md"), Some(t.hint));
    assert_eq!(colour("  ·  "), Some(t.hint));
}

/// A facts row too long for the details is cut at its end with `…`, two
/// columns before the edge, like any row.
#[test]
fn a_long_facts_row_is_cut_with_an_ellipsis() {
    let long = Welcome {
        branch: Some("feature/a-very-long-branch-name-for-a-small-terminal".to_string()),
        ..sample()
    };
    // 50 columns: 27 for the details.
    let row = text(&long.lines(50)[3]);
    assert_eq!(row, beside_neuron(2, "feature/a-very-long-branch…"));
}

mod details;
mod neurons;
