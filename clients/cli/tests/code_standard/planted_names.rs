//! One planted case per clause of each naming rule: each checker finds it,
//! and passes over a near miss.

use std::collections::BTreeSet;

use super::glossary;
use super::modules::comments;
use super::planted::{found, one};
use super::ratchet::Rows;

/// `count` lines `mod m<i>;`, from `m0`.
fn modules(count: usize) -> String {
    (0..count)
        .map(|i| format!("mod m{i};\n"))
        .collect::<Vec<_>>()
        .concat()
}

#[test]
fn finds_a_module_with_more_than_20_children() {
    let wide = format!("{}mod inline {{}}\n", modules(20));
    assert_eq!(
        found("wide-module", &[("p/src/lib.rs", &wide)]),
        one("p/src/lib.rs", 21)
    );
    // Twenty, a test module beside them, or a test file: not counted.
    let fits = format!("{}#[cfg(test)]\nmod tests;\n", modules(20));
    assert!(found("wide-module", &[("p/src/lib.rs", &fits)]).is_empty());
    let test_file = modules(21);
    assert!(found("wide-module", &[("p/src/tests.rs", &test_file)]).is_empty());
}

#[test]
fn finds_sibling_modules_a_plural_or_a_synonym_apart() {
    let source = "mod popover;\nmod popovers;\nmod ending;\nmod finish;\nmod open;\nmod close;\n\
                  mod record { }\n#[cfg(test)]\nmod log;\n";
    assert_eq!(
        found("sibling-names", &[("p/src/views/mod.rs", source)]),
        vec![
            ("p/src/views::ending+finish".to_string(), 1),
            ("p/src/views::popover+popovers".to_string(), 1),
        ]
    );
    // `open` and `close` are a pair, not one word; a test module has no
    // sibling; a test file is not read.
    let named = "mod turn;\nmod turns;\n";
    assert_eq!(
        found("sibling-names", &[("p/src/run.rs", named)]),
        one("p/src/run::turn+turns", 1)
    );
    assert!(found("sibling-names", &[("p/src/tests.rs", named)]).is_empty());
}

#[test]
fn finds_the_names_that_say_nothing() {
    let source = "fn handle() {}\nfn handle_key() {}\nfn load_inner() {}\nstruct JobInfo;\n\
                  struct Base { at: u8 }\n\
                  // `handle` the noun cannot be told from the verb: `job_handle` says which.\n\
                  fn handle_of() {}\n\
                  impl S { fn go(&self) { fn do_it() {} } }\ntrait T { fn execute(&self); }\n\
                  mod helpers {}\nfn run_with() {}\nfn run_with_events() {}\n";
    assert_eq!(
        found("vague-name", &[("p/src/utils.rs", source)]),
        one("p/src/utils.rs", 13)
    );
    assert_eq!(
        found("vague-name", &[("p/src/manager/mod.rs", "")]),
        one("p/src/manager/mod.rs", 1)
    );
    // A type that says what it holds, a verb with its object, and test code
    // are not counted.
    let near = "struct ReadData;\nstruct Information;\nfn run() {}\nfn process_group_id() {}\n\
                fn handler_count() {}\nfn run_within() {}\n\
                #[cfg(test)]\nmod tests { fn handle() {} struct JobInfo; }\n\
                impl S { #[cfg(test)] fn go(&self) {} }\n";
    assert!(found("vague-name", &[("p/src/jobs.rs", near)]).is_empty());
    let test_file = "fn handle() {}\nstruct JobInfo;\n";
    assert!(found("vague-name", &[("p/src/utils/tests.rs", test_file)]).is_empty());
}

#[test]
fn finds_the_short_forms_but_not_another_crates_name() {
    let source = "struct Paint { cap: usize }\n\
                  fn draw(ws: &View) { let msg = 1; ws.go(msg); }\n\
                  fn close() { let _ = items.iter().map(|cmd| cmd.len()); }\n\
                  macro_rules! planted { () => { let req = 1; }; }\n\
                  fn raw(r#ws: u8) -> u8 { r#ws }\n";
    assert_eq!(
        found("short-name", &[("p/src/a.rs", source)]),
        one("p/src/a.rs", 10)
    );
    // A field read after `.`, a name after `::`, a longer word and a string
    // are not counted; a test file is.
    let near = "fn f(&self) { let _ = self.cap + other::cap + caps_left + wsx; let _ = \"ws\"; }\n";
    assert!(found("short-name", &[("p/src/a.rs", near)]).is_empty());
    assert_eq!(
        found("short-name", &[("p/src/tests.rs", "fn f(ws: u8) {}")]),
        one("p/src/tests.rs", 1)
    );
}

#[test]
fn finds_a_parameter_of_a_tabled_type_not_named_its_word() {
    let source = "fn a(ws: &SessionView, m: &mut TraceMetrics) {}\n\
                  impl S { fn b(&self, f: &mut fmt::Formatter<'_>, config: Option<Arc<Config>>) {} }\n\
                  trait T { fn c(cap: &dyn Capability, out: &impl EventOut); }\n\
                  fn d() { fn inner(view: Box<SessionView>) {} }\n\
                  type Cfg = Arc<Config>;\nfn e(config: Cfg) { let _ = |ws: &SessionView| 1; }\n";
    assert_eq!(
        found("param-name", &[("p/src/tests.rs", source)]),
        one("p/src/tests.rs", 9)
    );
    // The word, a name ending in it, a type not in the table and a pattern
    // are not counted.
    let near = "fn a(session_view: &SessionView, left_session_view: &SessionView, \
                cfg: Arc<Config>, ws: &Workspace, (one, two): (SessionView, Config), \
                _: &Config, formatter: &mut Formatter) {}\n\
                type Cfg = Config;\nfn b(cfg: Cfg) { let _ = |session_view: &SessionView, ws| 1; }\n";
    assert!(found("param-name", &[("p/src/a.rs", near)]).is_empty());
}

#[test]
fn finds_a_call_with_two_bare_bools() {
    let source = "fn f() { archive(id, true, false); let _ = x.fold(true, false); }\n\
                  fn g() { let _ = vec![Self(false, true, 1)]; }\n\
                  fn h() { f::<u8>(true, false); x.fold::<Vec<u8>>(true, false); }\n";
    assert_eq!(
        found("bool-literals", &[("p/src/tests.rs", source)]),
        one("p/src/tests.rs", 5)
    );
    // One bare `bool`, a macro's own arguments, a tuple, a match arm's tuple
    // and named values are not counted.
    let near = "fn f() { set(true); assert_eq!(a, true); f(true, x); let pair = (true, false); \
                match pair { (true, false) => (false, true), _ => return (true, true) }; \
                set(Archive::Yes, Keep::No); let _ = a < b && c > (true, false); }\n";
    assert!(found("bool-literals", &[("p/src/a.rs", near)]).is_empty());
}

#[test]
fn finds_ticket_numbers_fix_tags_and_rule_numbers_in_comments() {
    // Built, so that this file carries no number of its own.
    let hash = '#';
    let source = format!(
        "/// Fixes {hash}388.\nfn f() {{}} // see {hash}12, {hash}1234\n/* {hash}77 */\n\
         /// a span `that ends\n/// here` ({hash}375)\nfn g() {{}}\n"
    );
    assert_eq!(
        found("ticket-number", &[("p/src/tests.rs", &source)]),
        one("p/src/tests.rs", 5)
    );
    // In a string or a code span, one digit or five, and a colour are not
    // counted.
    let near = format!(
        "// {hash}1 {hash}12345 {hash}1e1e1e {hash}[derive] `[Image {hash}10]`\n\
         const S: &str = \"{hash}388\";\n"
    );
    assert!(found("ticket-number", &[("p/src/a.rs", &near)]).is_empty());
    let fix = format!("// guards the hang ({}ix A)\nfn f() {{}}\n", 'F');
    assert_eq!(
        found("audit-tag", &[("p/src/a.rs", &fix)]),
        one("p/src/a.rs", 1)
    );
    let not_fix = "// (Fix) (Fix a) (Fixed A)\n";
    assert!(found("audit-tag", &[("p/src/a.rs", not_fix)]).is_empty());
    let rule = format!("// {}11 bounces, as {}6 does.\nfn f() {{}}\n", 'R', 'R');
    assert_eq!(
        found("rule-number", &[("p/src/a.rs", &rule)]),
        one("p/src/a.rs", 2)
    );
    let not_rule = "// R2D2, HR12, R123, R6a\nconst S: &str = \"R11\";\n";
    assert!(found("rule-number", &[("p/src/a.rs", not_rule)]).is_empty());
}

#[test]
fn a_comment_the_scan_cannot_close_fails_it() {
    assert_eq!(
        comments("fn f() {} // one\n/* two */ const S: &str = \"// no\";\n"),
        Ok(vec!["// one".to_string(), "/* two */".to_string()])
    );
    assert_eq!(
        comments("fn f() {}\n/* open"),
        Err("line 2: a comment or a string left open".to_string())
    );
}

/// A glossary of two entries: `run` cites a type, a variant and a field
/// three ways, and has two collisions; `turn` cites a folder.
const PLANTED_GLOSSARY: &str = "# Glossary\n\nWhat each word means.\n\n\
    **run**: one pass: `Runner` (`p/src/run.rs`) and `RunEnd::Done`\n(`p/src/end.rs`), its \
    `p/src/run.rs`.\nAlso used for: a process, `Run` (`q/src/jobs.rs`); a finished `!cmd`\n\
    (`p/src/shell.rs`, `Run::code`); a run of reads (`steps::fold_runs`, `p/src/steps.rs`).\n\n\
    **turn**: a message and what follows (`p/src/turn/`).\n";

/// The names each planted file declares; `p/src/gone.rs` cannot be read.
fn planted_declared(path: &str) -> Result<BTreeSet<String>, String> {
    let text = match path {
        "p/src/run.rs" => "pub struct Runner;",
        "p/src/end.rs" => "pub enum RunEnd { Done }",
        "q/src/jobs.rs" => "pub struct Run;",
        "p/src/shell.rs" => "pub struct Run { code: u8 }",
        "p/src/steps.rs" => "macro_rules! fold_runs { () => {} }",
        _ => return Err("not found".to_string()),
    };
    Ok(glossary::declared_names(
        &syn::parse_file(text).expect("a planted file"),
    ))
}

#[test]
fn the_glossary_is_read_and_what_it_states_is_checked() {
    let entries = glossary::parse(PLANTED_GLOSSARY).expect("the planted glossary");
    let words: Vec<&str> = entries.iter().map(|entry| entry.word.as_str()).collect();
    assert_eq!(words, ["run", "turn"]);
    assert_eq!(entries[0].collisions, 3);
    assert_eq!(
        entries[0].cites,
        ["p/src/run.rs", "p/src/end.rs", "p/src/run.rs"]
    );
    let pair = |item: &str, path: &str| (item.to_string(), path.to_string());
    assert_eq!(
        entries[0].items,
        [
            pair("Runner", "p/src/run.rs"),
            pair("RunEnd::Done", "p/src/end.rs"),
            pair("Run", "q/src/jobs.rs"),
            pair("Run::code", "p/src/shell.rs"),
            pair("steps::fold_runs", "p/src/steps.rs"),
        ]
    );
    let exists = |path: &str| path != "p/src/turn/";
    let faults = glossary::faults(&entries, &exists, &planted_declared);
    assert_eq!(faults, ["**turn** cites `p/src/turn/`, which is not there"]);
    // An item its file does not declare, a file that cannot be read, a
    // meaning with no path, and headwords out of order are each a fault.
    let wrong = "**turn**: a message: `Turn` (`p/src/run.rs`), `Gone` (`p/src/gone.rs`).\n\n\
                 **run**: one pass of the loop.\n";
    let entries = glossary::parse(wrong).expect("the planted glossary");
    assert_eq!(
        glossary::faults(&entries, &|_| true, &planted_declared),
        [
            "**run** is after **turn**: the headwords are in alphabetical order",
            "**turn** cites `Turn` in `p/src/run.rs`, which does not declare `Turn`",
            "**turn** cites `p/src/gone.rs`: not found",
            "**run** cites no path for its meaning",
        ]
    );
    // What is not an entry, after the first one, cannot be read.
    assert!(glossary::parse("**run**: a pass (`p/src/run.rs`).\n\nA stray line.\n").is_err());
    assert!(glossary::parse("**run**: a `pass (`p/src/run.rs`).\n").is_err());
    // A page with no entry is not a glossary.
    assert!(glossary::parse("# Glossary\n\nWhat each word means.\n").is_err());
}

#[test]
fn counts_collisions_and_types_named_a_headword_outside_its_files() {
    let entries = glossary::parse(PLANTED_GLOSSARY).expect("the planted glossary");
    let types = [
        ("p/src/run.rs", "Run"),
        ("q/src/jobs.rs", "Run"),
        ("p/src/shell.rs", "Run"),
        ("p/src/turn/mod.rs", "Turn"),
        ("p/src/other.rs", "Running"),
    ]
    .map(|(path, name)| (path.to_string(), name.to_string()));
    let rows = glossary::rows(&entries, &types);
    let expected = [
        (("glossary-type", "Run"), 2),
        (("glossary-type", "Turn"), 1),
        (("word-collision", "run"), 3),
    ]
    .map(|((rule, key), count)| ((rule.to_string(), key.to_string()), count));
    assert_eq!(rows, Rows::from(expected));
}
