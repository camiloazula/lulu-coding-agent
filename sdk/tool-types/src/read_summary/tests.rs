//! A listing's summary is told by its word, and a file's is not.

use super::*;

#[test]
fn a_listing_is_told_by_its_word_and_a_file_is_not() {
    assert!(is_listing(&format!("{LISTING_WORD} src (2 entries)")));
    assert!(!is_listing("FILE src/lib.rs (lines 1-2 of 2)"));
}
