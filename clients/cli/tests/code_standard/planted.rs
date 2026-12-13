//! One planted violation per rule: each checker finds it, and passes over a
//! near miss.

use std::collections::BTreeMap;

use super::ratchet::{self, Files, Rows, BLESS};
use super::{audit_tags, observe, SourceFile};

/// The `(key, count)` rows `rule` finds in `files`, each `(path, text)` in
/// the package before its `src` or `tests` folder.
fn found(rule: &str, files: &[(&str, &str)]) -> Vec<(String, usize)> {
    let files: Vec<SourceFile> = files
        .iter()
        .map(|(path, text)| SourceFile {
            path: (*path).to_string(),
            package: path
                .split("/src/")
                .next()
                .and_then(|before| before.split("/tests/").next())
                .unwrap_or_default()
                .to_string(),
            text: (*text).to_string(),
        })
        .collect();
    let observed = observe(&files).expect("the planted files parse");
    observed
        .rows
        .into_iter()
        .filter(|((name, _), _)| name == rule)
        .map(|((_, key), count)| (key, count))
        .collect()
}

fn one(key: &str, count: usize) -> Vec<(String, usize)> {
    vec![(key.to_string(), count)]
}

#[test]
fn finds_a_file_over_800_lines() {
    let long = "fn f() {}\n".repeat(801);
    let fits = "fn f() {}\n".repeat(800);
    assert_eq!(
        found("long-file", &[("p/src/a.rs", &long)]),
        one("p/src/a.rs", 1)
    );
    assert!(found("long-file", &[("p/src/a.rs", &fits)]).is_empty());
}

#[test]
fn finds_a_struct_over_20_fields_and_sums_a_cfg_pair() {
    let fields = |n: usize| {
        (0..n)
            .map(|i| format!("f{i}: u8, "))
            .collect::<Vec<_>>()
            .concat()
    };
    let wide = format!(
        "struct Wide {{ {} }}\nstruct Fits {{ {} }}",
        fields(21),
        fields(20)
    );
    let tuple = format!("struct Tuple({});", "u8,".repeat(30));
    let pair = format!(
        "#[cfg(unix)] struct Both {{ {} }}\n#[cfg(not(unix))] struct Both {{ {} }}",
        fields(21),
        fields(22)
    );
    assert_eq!(
        found("wide-struct", &[("p/src/a.rs", &wide)]),
        one("p/src/a.rs:Wide", 21)
    );
    assert!(found("wide-struct", &[("p/src/a.rs", &tuple)]).is_empty());
    assert_eq!(
        found("wide-struct", &[("p/src/a.rs", &pair)]),
        one("p/src/a.rs:Both", 43)
    );
}

#[test]
fn finds_an_inherent_impl_in_another_file() {
    let files = [
        (
            "p/src/shell.rs",
            "pub struct Shell; impl Shell { fn a() {} }",
        ),
        ("p/src/keys.rs", "impl super::Shell { fn b() {} }"),
        (
            "p/src/draw.rs",
            "impl Shell { fn c() {} } impl Default for Shell {}",
        ),
        ("p/src/trait_only.rs", "impl Clone for Shell {}"),
        (
            "p/src/inline.rs",
            "#[cfg(test)] mod tests { impl Shell { fn d() {} } }",
        ),
        ("p/src/tests.rs", "impl Shell { fn e() {} }"),
        ("q/src/other.rs", "impl Shell { fn f() {} }"),
    ];
    assert_eq!(found("foreign-impl", &files), one("p::Shell", 2));
}

#[test]
fn a_file_that_alone_declares_a_part_may_tie_it_to_the_whole() {
    let files = [
        (
            "p/src/shell.rs",
            "pub struct Shell { dock: dock::Dock, menu: Option<Box<Menu>>, rows: Vec<Row>, \
             git: Rc<Git>, view: Entity<View>, lists: Lists, state: State, pair: (Pair, u8) }",
        ),
        // A part held by value, or through `Option`, `Vec` and `Box`.
        ("p/src/dock.rs", "pub struct Dock; impl Shell { fn a() {} }"),
        (
            "p/src/menu.rs",
            "pub enum Menu { Open } impl Shell { fn b() {} }",
        ),
        ("p/src/rows.rs", "pub struct Row; impl Shell { fn c() {} }"),
        // A handle exempts nothing.
        ("p/src/git.rs", "pub struct Git; impl Shell { fn d() {} }"),
        ("p/src/view.rs", "pub struct View; impl Shell { fn e() {} }"),
        // Nor does a field of a field.
        ("p/src/lists.rs", "pub struct Lists { group: Group }"),
        (
            "p/src/group.rs",
            "pub struct Group; impl Shell { fn f() {} }",
        ),
        // Nor a name declared twice in the package.
        (
            "p/src/state.rs",
            "pub struct State; impl Shell { fn g() {} }",
        ),
        ("p/src/other.rs", "pub enum State { On }"),
        // Nor a type held some other way (in a tuple).
        ("p/src/pair.rs", "pub struct Pair; impl Shell { fn h() {} }"),
        // Every other file still counts, a part of a test's struct too.
        ("p/src/keys.rs", "pub struct Keys; impl Shell { fn i() {} }"),
        (
            "p/src/fake.rs",
            "pub struct Fake; impl Shell { fn j() {} } \
             #[cfg(test)] struct Shell { fake: Fake }",
        ),
    ];
    assert_eq!(found("foreign-impl", &files), one("p::Shell", 7));
}

#[test]
fn finds_a_file_name_and_a_type_name_used_in_two_files_of_a_package() {
    let files = [
        ("p/src/a/place.rs", "pub struct Place;"),
        ("p/src/b/place.rs", "pub enum Place { Here }"),
        ("p/src/a/mod.rs", "pub trait Seen {}"),
        ("p/src/b/mod.rs", "#[cfg(test)] struct Seen;"),
        ("p/src/c/tests.rs", "struct Place;"),
        (
            "p/src/sandbox.rs",
            "#[cfg(unix)] struct Sandbox;\n#[cfg(not(unix))] struct Sandbox;",
        ),
        ("q/src/place.rs", "struct Place;"),
    ];
    assert_eq!(found("duplicate-file-name", &files), one("p::place.rs", 2));
    assert_eq!(found("duplicate-type-name", &files), one("p::Place", 2));
}

#[test]
fn finds_audit_tags_and_rule_numbers_but_not_a_local_name_or_a_comment() {
    // Built, so that this file carries no tag of its own.
    let tag = |severity: char, number: u8| format!("({severity}{number})");
    let tagged = format!("// fixes a hang {}, and {}.\n", tag('H', 12), tag('C', 5));
    assert_eq!(audit_tags(&tagged), 2);
    assert_eq!(audit_tags("// (HTTP2), (H123), H12, (X1), (M)\n"), 0);
    let source = "mod r12;\nfn r11_feedback() {}\nconst R11_MAX: u8 = 1;\n\
                  fn f() { let r1 = 2; let s = \"r11_feedback\"; }\n// R12 bounces\n";
    assert_eq!(
        found("rule-number", &[("p/src/r11.rs", source)]),
        one("p/src/r11.rs", 4)
    );
    let near = "fn f() { let r1 = 2; let r2 = r1; let rr11_x = 0; } // r11_feedback";
    assert!(found("rule-number", &[("p/src/r.rs", near)]).is_empty());
    assert_eq!(
        found(
            "audit-tag",
            &[("p/src/a.rs", &format!("/// {}.\nfn f() {{}}", tag('M', 1)))]
        ),
        one("p/src/a.rs", 1)
    );
}

#[test]
fn finds_a_visible_signature_failing_with_a_string() {
    let source = "pub fn a() -> Result<(), String> { Ok(()) }\n\
                  pub(crate) fn b() -> Result<(), String> { Ok(()) }\n\
                  fn private() -> Result<(), String> { Ok(()) }\n\
                  pub fn c() -> Result<(), Error> { Ok(()) }\n\
                  pub fn d() -> Result<String, u8> { Ok(String::new()) }\n\
                  pub(super) fn g(run: impl FnOnce(u8) -> Result<(), String>) {}\n\
                  pub fn h<F>(run: F) where F: Fn() -> Option<Result<u8, String>> {}\n\
                  pub struct S;\n\
                  impl S { pub fn e(&self) -> std::result::Result<u8, std::string::String> { Ok(1) } }\n\
                  impl Check for S { fn check(&self) -> Result<(), String> { Ok(()) } }\n\
                  pub trait Check { fn check(&self) -> Result<(), String>; fn fine(&self); }\n\
                  trait Hidden { fn check(&self) -> Result<(), String>; }\n\
                  #[cfg(test)] mod tests { pub fn f() -> Result<(), String> { Ok(()) } }\n";
    assert_eq!(
        found("string-error", &[("p/src/a.rs", source)]),
        one("p/src/a.rs", 6)
    );
    assert!(found("string-error", &[("p/src/tests.rs", source)]).is_empty());
}

#[test]
fn an_out_of_line_test_module_and_a_cfg_test_file_are_test_code() {
    let failing = "pub fn a() -> Result<(), String> { Ok(()) }";
    let files = [
        ("p/src/lib.rs", "#[cfg(test)] mod checks; mod real;"),
        ("p/src/checks.rs", failing),
        ("p/src/checks/deep.rs", failing),
        (
            "p/src/fixture.rs",
            "#![cfg(test)]\npub fn a() -> Result<(), String> { Ok(()) }",
        ),
        ("p/src/fixture/inner.rs", failing),
        ("p/src/real.rs", failing),
    ];
    assert_eq!(found("string-error", &files), one("p/src/real.rs", 1));
}

#[test]
fn finds_a_raw_key_outside_the_keymap() {
    let source = "fn f() {\n\
                  match stroke.key.as_str() { _ => {} }\n\
                  if event.keystroke.key == \"escape\" {}\n\
                  if keystroke.key_char.as_deref() == Some(\"?\") {}\n\
                  if slot.key == key {}\n\
                  let key = \"enter\";\n\
                  }\n\
                  #[cfg(test)]\nmod tests { fn g() { let _ = stroke.key.as_str(); } }\n";
    let app = "clients/app/src/views/x.rs";
    assert_eq!(found("raw-key", &[(app, source)]), one(app, 3));
    assert!(found("raw-key", &[("clients/app/src/keymap.rs", source)]).is_empty());
    assert!(found("raw-key", &[("clients/app/tests/keys.rs", source)]).is_empty());
    assert!(found("raw-key", &[("clients/cli/src/keys.rs", source)]).is_empty());
}

#[test]
fn finds_a_drawing_function_that_takes_a_view_by_mut() {
    let view = "pub struct View;\n\
                impl Render for View { fn render(&mut self) -> Div { div() } }\n";
    let source = "fn a(view: &mut View, cx: &mut Context<View>) -> impl IntoElement { div() }\n\
                  pub(super) fn b(view: &mut super::View) -> Option<AnyElement> { None }\n\
                  fn c(view: &mut View) -> Vec<Stateful<Div>> { Vec::new() }\n\
                  fn d(view: &mut Alias) -> impl Element { div() }\n\
                  fn reads(view: &View) -> AnyElement { todo!() }\n\
                  fn writes(view: &mut View) -> usize { 0 }\n\
                  fn other(state: &mut State, cx: &mut Context<View>) -> Div { div() }\n\
                  type Alias = View;\n\
                  impl View {\n\
                      fn method(&mut self) -> Div { div() }\n\
                      fn typed(self: &mut Self) -> AnyView { todo!() }\n\
                      fn reads(&self) -> Div { div() }\n\
                  }\n\
                  impl Alias { fn aliased(&mut self) -> Div { div() } }\n\
                  impl State {\n\
                      fn state(&mut self) -> Div { div() }\n\
                      fn takes(&self, view: &mut View) -> Div { div() }\n\
                  }\n\
                  impl Paint for State { fn paint(&mut self, view: &mut View) -> Div { div() } }\n\
                  impl RenderOnce for State { fn render(self, view: &mut View) -> Div { div() } }\n\
                  #[cfg(test)] mod tests { fn t(view: &mut View) -> Div { div() } }\n";
    let app = "clients/app/src/views/x.rs";
    let view_file = ("clients/app/src/views/view.rs", view);
    assert_eq!(
        found("mutable-draw", &[view_file, (app, source)]),
        one(app, 9)
    );
    assert!(found("mutable-draw", &[(app, source)]).is_empty());
    assert!(found(
        "mutable-draw",
        &[view_file, ("clients/app/src/views/tests.rs", source)]
    )
    .is_empty());
    assert!(found(
        "mutable-draw",
        &[("q/src/view.rs", view), ("q/src/x.rs", source)]
    )
    .is_empty());
}

#[test]
fn finds_poison_recovery_and_char_boundary_checks() {
    let source = "fn f() {\n\
                  let a = lock.lock().unwrap_or_else(PoisonError::into_inner);\n\
                  let b = lock.lock().unwrap_or_else(|e| e.into_inner());\n\
                  let c = lock.lock().unwrap_or_else(|e| { e.into_inner() });\n\
                  let d = match lock.try_lock() { Err(TryLockError::Poisoned(p)) => p.into_inner(), _ => 0 };\n\
                  let g = match lock.lock() { Ok(guard) => guard, Err(p) => p.into_inner() };\n\
                  let h = writer.into_inner();\n\
                  let k = list.iter().map(|w| w.into_inner());\n\
                  let m = lock.lock().unwrap_or_else(|e| { log(); e.into_inner() });\n\
                  let o = match next() { Ok(cell) => cell.into_inner(), Err(p) => other(p) };\n\
                  let q = text.is_char_boundary(3);\n\
                  // text.is_char_boundary(4) and PoisonError::into_inner\n\
                  }\n";
    assert_eq!(
        found("poison-recovery", &[("p/src/a.rs", source)]),
        one("p/src/a.rs", 5)
    );
    assert_eq!(
        found("char-boundary", &[("p/src/a.rs", source)]),
        one("p/src/a.rs", 1)
    );
}

#[test]
fn counts_inner_allows_and_silenced_limits() {
    let source = "#![allow(dead_code)]\n#![expect(clippy::min_ident_chars, reason = \"x\")]\n\
                  #[allow(dead_code)] fn a() {}\n\
                  #[expect(clippy::too_many_lines, clippy::too_many_arguments, reason = \"x\")]\n\
                  fn b() {}\n\
                  #[cfg_attr(test, expect(clippy::too_many_lines))] fn c() {}\n\
                  #[expect(clippy::expect_used, reason = \"x\")] fn d() {}\n\
                  /// clippy::too_many_lines in a doc\nfn e() {}\n";
    let file = [("p/src/a.rs", source)];
    assert_eq!(found("inner-allow", &file), one("p/src/a.rs", 1));
    assert_eq!(found("expect-too_many_lines", &file), one("p/src/a.rs", 2));
    assert_eq!(
        found("expect-too_many_arguments", &file),
        one("p/src/a.rs", 1)
    );
    assert_eq!(found("expect-min_ident_chars", &file), one("p/src/a.rs", 1));
    assert!(found("expect-expect_used", &file).is_empty());
}

#[test]
fn the_ratchet_names_what_grew_with_its_files_and_what_shrank() {
    let row = |rule: &str, key: &str, count: usize| ((rule.to_string(), key.to_string()), count);
    let baseline: Rows = BTreeMap::from([
        row("long-file", "a.rs", 1),
        row("long-file", "b.rs", 1),
        row("foreign-impl", "p::Shell", 1),
    ]);
    let files = Files::from([(
        ("foreign-impl".to_string(), "p::Shell".to_string()),
        vec!["p/src/keys.rs".to_string(), "p/src/draw.rs".to_string()],
    )]);
    assert!(ratchet::mismatch(&baseline, &baseline, &files).is_none());
    let observed: Rows = BTreeMap::from([
        row("long-file", "a.rs", 1),
        row("foreign-impl", "p::Shell", 2),
        row("audit-tag", "c.rs", 1),
    ]);
    let message = ratchet::mismatch(&baseline, &observed, &files).expect("a mismatch");
    let (grew, shrank) = message.split_once("Shrunk").expect("both sections");
    assert!(grew.contains("p::Shell\t2\t(baseline 1)\n      p/src/keys.rs\n      p/src/draw.rs"));
    assert!(grew.contains("c.rs\t1\t(new)") && !grew.contains(BLESS));
    assert!(shrank.contains("b.rs\t0\t(baseline 1: remove the row)") && shrank.contains(BLESS));
    assert_eq!(ratchet::parse(&ratchet::render(&observed)), Ok(observed));
    assert!(ratchet::parse("long-file\ta.rs\n").is_err());
}
