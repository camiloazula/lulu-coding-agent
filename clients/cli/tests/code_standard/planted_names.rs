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
