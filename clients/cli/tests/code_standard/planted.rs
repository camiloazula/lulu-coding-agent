//! One planted violation per rule: each checker finds it, and passes over a
//! near miss.

use super::modules::{lex, Lexed};
use super::{audit_tags, observe, Observed, SourceFile};

/// What the scan observes in `files`, each `(path, text)` in the package
/// before its `src` or `tests` folder.
fn scan(files: &[(&str, &str)]) -> Observed {
    read(files).expect("the planted files parse")
}

/// What the scan observes in `files`, or the files it cannot read.
pub(crate) fn read(files: &[(&str, &str)]) -> Result<Observed, Vec<String>> {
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
    observe(&files)
}

/// The `(key, count)` rows `rule` finds in `files`.
pub(crate) fn found(rule: &str, files: &[(&str, &str)]) -> Vec<(String, usize)> {
    scan(files)
        .rows
        .into_iter()
        .filter(|((name, _), _)| name == rule)
        .map(|((_, key), count)| (key, count))
        .collect()
}

/// The `(key, files)` behind each package-wide row `rule` finds in `files`.
fn found_files(rule: &str, files: &[(&str, &str)]) -> Vec<(String, Vec<String>)> {
    scan(files)
        .files
        .into_iter()
        .filter(|((name, _), _)| name == rule)
        .map(|((_, key), involved)| (key, involved))
        .collect()
}

pub(crate) fn one(key: &str, count: usize) -> Vec<(String, usize)> {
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
             git: Rc<Git>, view: Entity<View>, lists: Lists, state: State, pair: (Pair, u8), \
             id: Id, span: Span, mark: Mark }",
        ),
        // A part, a struct with named fields or an enum, held by value, or
        // through `Option`, `Vec` and `Box`.
        (
            "p/src/dock.rs",
            "pub struct Dock { wide: bool } impl Shell { fn a() {} }",
        ),
        (
            "p/src/menu.rs",
            "pub enum Menu { Open } impl Shell { fn b() {} }",
        ),
        (
            "p/src/rows.rs",
            "pub struct Row { name: String } impl Shell { fn c() {} }",
        ),
        // A handle exempts nothing.
        ("p/src/git.rs", "pub struct Git; impl Shell { fn d() {} }"),
        ("p/src/view.rs", "pub struct View; impl Shell { fn e() {} }"),
        // A part of a part is a part.
        ("p/src/lists.rs", "pub struct Lists { group: Group }"),
        (
            "p/src/group.rs",
            "pub struct Group { open: bool } impl Shell { fn f() {} }",
        ),
        // Nor a name declared twice in the package.
        (
            "p/src/state.rs",
            "pub struct State { on: bool } impl Shell { fn g() {} }",
        ),
        ("p/src/other.rs", "pub enum State { On }"),
        // Nor a type held some other way (in a tuple).
        (
            "p/src/pair.rs",
            "pub struct Pair { left: u8 } impl Shell { fn h() {} }",
        ),
        // Nor an id: a newtype or a tuple struct; nor a unit struct.
        (
            "p/src/id.rs",
            "pub struct Id(pub u64); impl Shell { fn k() {} }",
        ),
        (
            "p/src/span.rs",
            "pub struct Span(u32, u32); impl Shell { fn l() {} }",
        ),
        ("p/src/mark.rs", "pub struct Mark; impl Shell { fn m() {} }"),
        // Every other file still counts, a part of a test's struct too.
        ("p/src/keys.rs", "pub struct Keys; impl Shell { fn i() {} }"),
        (
            "p/src/fake.rs",
            "pub struct Fake { on: bool } impl Shell { fn j() {} } \
             #[cfg(test)] struct Shell { fake: Fake }",
        ),
    ];
    let foreign = [
        "fake", "git", "id", "keys", "mark", "pair", "span", "state", "view",
    ]
    .map(|name| format!("p/src/{name}.rs"));
    assert_eq!(
        found("foreign-impl", &files),
        one("p::Shell", foreign.len())
    );
    assert_eq!(
        found_files("foreign-impl", &files),
        vec![("p::Shell".to_string(), foreign.to_vec())]
    );
}

#[test]
fn a_part_of_a_part_to_any_depth_may_tie_it_to_the_whole() {
    let files = [
        (
            "p/src/shell.rs",
            "pub struct Shell { lists: Lists, state: State }",
        ),
        (
            "p/src/lists.rs",
            "pub struct Lists { group: Option<Group>, kept: HashMap<u8, Kept> }",
        ),
        // Two levels down, and three.
        (
            "p/src/group.rs",
            "pub struct Group { fold: Vec<Fold> } impl Shell { fn a() {} }",
        ),
        (
            "p/src/fold.rs",
            "pub enum Fold { Open } impl Shell { fn b() {} }",
        ),
        // A struct held only in a map is no part, at any depth.
        (
            "p/src/kept.rs",
            "pub struct Kept { on: bool } impl Shell { fn c() {} }",
        ),
        // Nor does a part declared twice lead to the parts it holds.
        ("p/src/state.rs", "pub struct State { inner: Inner }"),
        ("p/src/other.rs", "pub enum State { On }"),
        (
            "p/src/inner.rs",
            "pub struct Inner { on: bool } impl Shell { fn d() {} }",
        ),
    ];
    assert_eq!(
        found_files("foreign-impl", &files),
        vec![(
            "p::Shell".to_string(),
            vec!["p/src/inner.rs".to_string(), "p/src/kept.rs".to_string()]
        )]
    );
}

#[test]
fn a_type_from_outside_the_crate_is_no_part() {
    // `Range`, `Point` and `Bound` are other crates' types that share a name
    // with one of the package's: the package's own is no part of `Shell`.
    // A name a `use` brings in from the crate, or from a module the file
    // declares, is still the crate's.
    let files = [
        (
            "p/src/shell.rs",
            "use gpui::Point; use std::ops; use crate::grid::Cell; mod spot; use spot::Spot; \
             pub struct Shell { span: std::ops::Range<usize>, at: Point, \
             edge: Option<ops::Bound<u8>>, cell: Cell, spot: Spot, ring: Ring }",
        ),
        (
            "p/src/range.rs",
            "pub struct Range { start: u8 } impl Shell { fn a() {} }",
        ),
        (
            "p/src/point.rs",
            "pub struct Point { x: u8 } impl Shell { fn b() {} }",
        ),
        (
            "p/src/bound.rs",
            "pub enum Bound { Open } impl Shell { fn c() {} }",
        ),
        (
            "p/src/cell.rs",
            "pub struct Cell { on: bool } impl Shell { fn d() {} }",
        ),
        (
            "p/src/spot.rs",
            "pub struct Spot { on: bool } impl Shell { fn e() {} }",
        ),
        // A cycle of parts ends: `Ring` holds `Loop`, which holds `Ring`.
        ("p/src/ring.rs", "pub struct Ring { back: Vec<Loop> }"),
        (
            "p/src/loop.rs",
            "pub struct Loop { ring: Box<Ring> } impl Shell { fn f() {} }",
        ),
        (
            "p/src/stray.rs",
            "pub struct Stray { on: bool } impl Shell { fn g() {} }",
        ),
    ];
    assert_eq!(
        found_files("foreign-impl", &files),
        vec![(
            "p::Shell".to_string(),
            ["bound", "point", "range", "stray"]
                .map(|name| format!("p/src/{name}.rs"))
                .to_vec()
        )]
    );
}

#[test]
fn a_target_declared_twice_takes_no_part() {
    // Two `Sheet`s, each holding a part the other does not: neither part's
    // file may write an `impl Sheet`, for which `Sheet` it ties is not known.
    let files = [
        ("p/src/settings.rs", "pub struct Sheet { page: Page }"),
        ("p/src/help.rs", "pub struct Sheet { tab: Tab }"),
        (
            "p/src/page.rs",
            "pub struct Page { at: u8 } impl Sheet { fn a() {} }",
        ),
        (
            "p/src/tab.rs",
            "pub enum Tab { One } impl Sheet { fn b() {} }",
        ),
    ];
    assert_eq!(
        found_files("foreign-impl", &files),
        vec![(
            "p::Sheet".to_string(),
            vec!["p/src/page.rs".to_string(), "p/src/tab.rs".to_string()]
        )]
    );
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
fn finds_audit_tags_and_rule_numbers_but_not_a_local_name() {
    // Built, so that this file carries no tag of its own.
    let tag = |severity: char, number: u8| format!("({severity}{number})");
    let tagged = format!("// fixes a hang {}, and {}.\n", tag('H', 12), tag('C', 5));
    assert_eq!(audit_tags(&tagged), 2);
    assert_eq!(audit_tags("// (HTTP2), (H123), H12, (X1), (M)\n"), 0);
    let source = "mod r12;\nfn r11_feedback() {}\nconst R11_MAX: u8 = 1;\n\
                  fn f() { let r1 = 2; let s = \"r11_feedback\"; }\n// R12 bounces\n";
    assert_eq!(
        found("rule-number", &[("p/src/r11.rs", source)]),
        one("p/src/r11.rs", 5)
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
fn finds_an_error_written_as_text_in_every_position() {
    let source = "pub fn a() -> Result<(), String> { Ok(()) }\n\
                  pub(crate) fn b() -> Result<(), String> { Ok(()) }\n\
                  fn private() -> Result<(), String> { Ok(()) }\n\
                  fn word() -> Result<(), &'static str> { Ok(()) }\n\
                  pub(super) fn g(run: impl FnOnce(u8) -> Result<(), String>) {}\n\
                  pub fn h<F>(run: F) where F: Fn() -> Option<Result<u8, String>> {}\n\
                  fn closure() { let f = || -> Result<(), String> { Ok(()) }; }\n\
                  fn turbofish() { let v = it.collect::<Result<Vec<u8>, String>>(); }\n\
                  fn variant() { let v = run().map(|x| Ok::<_, String>(x)); }\n\
                  fn qualified() { let v = std::result::Result::<u8, &str>::Err(\"x\"); }\n\
                  pub struct S { done: Option<Result<(), String>>, fine: u8 }\n\
                  enum Reply { Done(Result<u8, String>), Named { result: Result<(), String> } }\n\
                  type Answer = Result<u8, String>;\n\
                  type Words = String;\n\
                  impl S { pub fn e(&self) -> std::result::Result<u8, std::string::String> { Ok(1) } }\n\
                  impl Check for S { fn check(&self) -> Result<(), String> { Ok(()) } }\n\
                  pub trait Check { fn check(&self) -> Result<(), String>; fn fine(&self); }\n\
                  trait Hidden { fn check(&self) -> Result<(), String>; }\n\
                  #[cfg(test)] mod tests { pub fn f() -> Result<(), String> { Ok(()) } }\n";
    assert_eq!(
        found("string-error", &[("p/src/a.rs", source)]),
        one("p/src/a.rs", 19)
    );
    // A signature counts once however many of its parameters hold one, and
    // a body once however many of its types do.
    let boxed = "fn boxed(x: Result<u8, Box<str>>, y: Result<u8, Cow<'_, str>>) {}";
    let body = "fn body() { let x: Result<u8, String> = Ok(1); let y: Result<u8, String> = x; }";
    assert_eq!(
        found("string-error", &[("p/src/a.rs", boxed)]),
        one("p/src/a.rs", 1)
    );
    assert_eq!(
        found("string-error", &[("p/src/a.rs", body)]),
        one("p/src/a.rs", 1)
    );
    let typed = "pub fn c() -> Result<(), Error> { Ok(()) }\n\
                 pub fn d() -> Result<String, u8> { Ok(String::new()) }\n\
                 fn i() -> io::Result<String> { Ok(String::new()) }\n\
                 fn j() -> Result<&'static str, Box<dyn Error>> { Ok(\"\") }\n\
                 fn k() { let x: Result<String, Error> = Ok(String::new()); }\n\
                 fn l() { let x = Ok::<String, Error>(String::new()); let y = Err::<_, u8>(1); }\n\
                 type Label = &'static str;\n\
                 struct T { name: String, done: Result<(), Error> }\n";
    assert!(found("string-error", &[("p/src/a.rs", typed)]).is_empty());
    assert!(found("string-error", &[("p/src/tests.rs", source)]).is_empty());
}

#[test]
fn finds_an_error_variant_that_only_carries_words() {
    let source = "#[derive(Debug, thiserror::Error)]\n\
                  pub enum E {\n\
                      #[error(\"{0}\")] Words(String),\n\
                      #[error(\"{0}\")] Fixed(&'static str),\n\
                      #[error(\"{reason}\")] Named { reason: String },\n\
                      #[error(\"{}\", .0)] Shown(String),\n\
                      #[error(\"{}\", .reason)] ShownNamed { reason: String },\n\
                      #[error(\"{}\", .0.trim())] Trimmed(String),\n\
                      #[error(\"{}\", .why)] Other { reason: String },\n\
                      #[error(\"model: {0}\")] Model(String),\n\
                      #[error(\"{0}\")] Typed(std::io::Error),\n\
                      #[error(\"{0}: {1}\")] Two(String, String),\n\
                      #[error(transparent)] Inner(Box<str>),\n\
                      #[error(\"done\")] Done,\n\
                  }\n\
                  #[derive(Debug, Error)] #[error(\"{0}\")] pub struct Said(pub String);\n\
                  #[derive(Debug, Error)] #[error(\"said: {0}\")] pub struct Told(pub String);\n\
                  #[derive(Debug)] pub enum Plain { Words(String) }\n\
                  #[cfg(test)] #[derive(Debug, Error)] enum T { #[error(\"{0}\")] W(String) }\n";
    assert_eq!(
        found("opaque-error", &[("p/src/a.rs", source)]),
        one("p/src/a.rs", 6)
    );
    assert!(found("opaque-error", &[("p/src/tests.rs", source)]).is_empty());
}

#[test]
fn finds_code_that_branches_on_words_written_for_a_reader() {
    let source = "fn f(error: &str, words: String, envelope: Envelope) -> bool {\n\
                  let a = error.starts_with(\"Sandbox initialization failed\");\n\
                  let b = (*error).contains(\"Operation not permitted\");\n\
                  let c = envelope.summary.eq_ignore_ascii_case(\"file not found\");\n\
                  let d = words.find(\"no close name. \");\n\
                  let e = envelope.reason == \"denied\" || \"gone\" != message;\n\
                  let g = list.iter().any(|summary| summary.starts_with(\"DIR \"));\n\
                  let h = error.to_string().starts_with(\"Sandbox\");\n\
                  let i = envelope.message.as_str().to_lowercase() == \"denied\";\n\
                  let seen = stderr.to_lowercase().contains(\"denied\") || error.len() == 0;\n\
                  let fine = stderr.contains(\"denied\") || text.contains(\"x\") || line == \"y\";\n\
                  let typed = error.contains(needle) || error == other;\n\
                  let quiet = format!(\"{}\", error.contains(\"hidden in a macro\"));\n\
                  a\n\
                  }\n\
                  #[cfg(test)] mod tests { fn t(error: &str) -> bool { error.contains(\"x\") } }\n";
    assert_eq!(
        found("prose-match", &[("p/src/a.rs", source)]),
        one("p/src/a.rs", 9)
    );
    assert!(found("prose-match", &[("p/src/tests.rs", source)]).is_empty());
}

#[test]
fn finds_an_error_made_text_on_its_way_up() {
    let source = "fn f(path: &Path) -> Result<u8, Error> {\n\
                  let a = read(path).map_err(|error| error.to_string());\n\
                  let b = read(path).map_err(|error| format!(\"{}: {error}\", path.display()));\n\
                  let c = read(path).map_err(|_| { std::format!(\"unreadable\") });\n\
                  let d = read(path).map_err(ToString::to_string);\n\
                  let e = read(path).map_err(|error| { error.to_string() });\n\
                  let typed = read(path).map_err(Error::Read);\n\
                  let wrapped = read(path).map_err(|error| Error::Read(error.to_string()));\n\
                  let more = read(path).map_err(|error| { log(&error); error.to_string() });\n\
                  let quiet = vec![read(path).map_err(|error| error.to_string())];\n\
                  Ok(1)\n\
                  }\n\
                  #[cfg(test)] mod tests { fn t() { read(p).map_err(|e| e.to_string()); } }\n";
    assert_eq!(
        found("stringified-error", &[("p/src/a.rs", source)]),
        one("p/src/a.rs", 5)
    );
    assert!(found("stringified-error", &[("p/src/tests.rs", source)]).is_empty());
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
    assert!(found("raw-key", &[("clients/app/src/keymap/typed.rs", source)]).is_empty());
    let beside = "clients/app/src/keymap_notes.rs";
    assert_eq!(found("raw-key", &[(beside, source)]), one(beside, 3));
    let elsewhere = "clients/app/src/views/keymap/a.rs";
    assert_eq!(found("raw-key", &[(elsewhere, source)]), one(elsewhere, 3));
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
    let helper = "sdk/poisoned-lock/src/recover.rs";
    assert!(found("poison-recovery", &[(helper, source)]).is_empty());
    let beside = "sdk/poisoned-lock/src/other.rs";
    assert_eq!(
        found("poison-recovery", &[(beside, source)]),
        one(beside, 5)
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
fn finds_an_inline_test_module_over_80_lines_past_strings_and_comments() {
    // A module of `lines` lines, from `mod` to its closing brace.
    let module = |head: &str, lines: usize| {
        let body = "    fn t() {}\n".repeat(lines - 2);
        format!("{head} {{\n{body}}}\n")
    };
    let quiet = "    const RAW: &str = r#\"\n}\nmod fake {\n\"#;\n\
                 \x20   const TEXT: &str = \"}\\\" {\";\n\
                 \x20   const OPEN: char = '{';\n\
                 \x20   fn lifetime<'a>(text: &'a str) -> &'a str { text }\n\
                 \x20   // }\n    /* } /* { */ } */\n";
    let literals = r###"    const BYTES: &[u8] = b"}\" {";
    const BYTE: u8 = b'{';
    const C_TEXT: &CStr = c"}";
    const RAW_C: &CStr = cr#"}"#;
    const ESCAPED: char = '\u{7B}';
    const QUOTE: char = '"';
    const APOSTROPHE: char = '\'';
    const HASHES: &str = r##"}"#{"##;
"###;
    let filler = 81 - 2 - quiet.lines().count() - literals.lines().count();
    let long = format!(
        "fn f() {{}}\n#[cfg(test)]\nmod tests {{\n{quiet}{literals}{}}}\nmod outer {{\n{}}}\n\
         {}{}fn helper() {{\n{}}}\n",
        "    fn t() {}\n".repeat(filler),
        module("#[cfg(test)]\nmod deep", 81),
        module("#[cfg(test)]\nmod r#checks", 81),
        module("#[cfg(all(test, unix))]\nmod unix_tests", 81),
        module("    #[cfg(test)]\n    mod in_body", 81),
    );
    assert_eq!(
        found("inline-tests", &[("p/src/a.rs", &long)]),
        one("p/src/a.rs", 5)
    );
    // At 80 lines, under another `cfg`, in a macro's body or in a test file,
    // it is not counted; a module is matched by its name and place, not only
    // its name.
    let fits = format!(
        "{}{}{}{}macro_rules! planted {{\n() => {{\n{}}};\n}}\n",
        module("#[cfg(test)]\nmod tests", 80),
        module("#[cfg(not(test))]\nmod imp", 81),
        module("#[cfg(test)]\nmod imp", 3),
        module("#[cfg(any(unix, not(test)))]\nmod other", 81),
        module("#[cfg(test)]\nmod in_macro", 81),
    );
    assert!(found("inline-tests", &[("p/src/a.rs", &fits)]).is_empty());
    let test_file = module("#[cfg(test)]\nmod more", 81);
    assert!(found("inline-tests", &[("p/src/tests.rs", &test_file)]).is_empty());
}

#[test]
fn a_module_the_scan_cannot_read_fails_it() {
    // In a nested block, `syn`'s walk does not see it, and the lexer does.
    let nested = "fn f() {\n    {\n        #[cfg(test)]\n        mod hidden {}\n    }\n}\n";
    let Err(errors) = read(&[("p/src/a.rs", nested)]) else {
        panic!("a module the scan cannot read passes it");
    };
    assert!(
        errors[0].starts_with("p/src/a.rs: inline module 1 cannot be read"),
        "{errors:?}"
    );
}

#[test]
fn the_lexer_finds_each_module_and_its_lines() {
    let text = "mod a {\n    mod r#b { fn f() { m!(mod c {}); } }\n\n}\n\
                macro_rules! d { () => { mod e {} } }\n";
    let lexed = |within: &[&str], name: &str, lines: usize| Lexed {
        within: within.iter().map(ToString::to_string).collect(),
        name: name.to_string(),
        lines,
    };
    assert_eq!(
        lex(text),
        Ok(vec![lexed(&[], "a", 4), lexed(&["a"], "r#b", 1)])
    );
    assert_eq!(lex("mod a { ( }"), Err("line 1: an unmatched `}`".into()));
    assert_eq!(lex("\nmod a {"), Err("line 2: a `}` left open".into()));
}

#[test]
fn finds_a_type_in_a_crates_root_file() {
    let root = "pub mod a;\nmod b { pub struct Inner; impl Inner {} }\n\
                pub struct S { at: u8 }\npub enum E { One }\nunion U { a: u8 }\n\
                impl S {}\nimpl Default for S { fn default() -> Self { S { at: 0 } } }\n\
                pub fn f() {}\nconst C: u8 = 1;\npub use a::A;\n\
                #[cfg(test)] mod tests { struct T; impl T {} }\n\
                #[cfg(test)] struct Fake;\n";
    let map = "pub mod a;\npub use a::A;\npub fn run() {}\nconst C: u8 = 1;\n";
    let rows = found(
        "root-type",
        &[
            ("sdk/p/src/lib.rs", root),
            ("clients/q/src/main.rs", "struct S; impl S {} fn main() {}"),
            ("capabilities/r/src/lib.rs", map),
            ("sdk/p/src/a.rs", "pub struct A; impl A {}"),
            ("sdk/p/src/bin/tool.rs", "struct S; fn main() {}"),
            ("examples/e/src/lib.rs", "pub struct S;"),
            ("sdk/p/tests/lib.rs", "struct S;"),
        ],
    );
    assert_eq!(
        rows,
        vec![
            ("clients/q/src/main.rs".to_string(), 2),
            ("sdk/p/src/lib.rs".to_string(), 7),
        ]
    );
}

#[test]
fn finds_a_terminal_draw_that_takes_more_than_the_frame_by_mut() {
    let rows = found(
        "mutable-draw",
        &[
            (
                "clients/cli/src/tui/a.rs",
                "pub fn render(app: &mut App, frame: &mut Frame) {}\n\
                 pub fn fine(app: &App, frame: &mut Frame) {}\n\
                 pub fn grow(app: &mut App) {}\n\
                 fn queue(app: &App, frame: &mut crate::terminal::Frame, list: &mut Vec<u8>) {}\n\
                 impl Card { fn draw(&mut self, frame: &mut Frame) {} fn read(&self, frame: &mut Frame) {} }\n\
                 #[cfg(test)] fn fake(app: &mut App, frame: &mut Frame) {}\n",
            ),
            ("clients/cli/src/tui/tests.rs", "fn render(app: &mut App, frame: &mut Frame) {}"),
            ("clients/acp/src/a.rs", "fn render(app: &mut App, frame: &mut Frame) {}"),
        ],
    );
    assert_eq!(rows, one("clients/cli/src/tui/a.rs", 3));
}
