//! One planted case per clause of each naming rule: each checker finds it,
//! and passes over a near miss.

use super::planted::{found, one};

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
