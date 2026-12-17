//! What `format_file` answers, each answer whole: the code, the summary,
//! `next`, and the data, with the excerpt held by its length, its first and
//! last lines (their first 40 characters) and a digest of its bytes.

use std::fmt::Write as _;

use super::*;

/// FNV-1a over the bytes: a digest that does not depend on the toolchain.
fn digest(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The answer as one text, every field the model reads in it.
fn answer(bytes: Vec<u8>, start_line: Option<i64>, end_line: Option<i64>) -> String {
    let response = format_file("f.txt".into(), "/w/f.txt", bytes, start_line, end_line);
    let mut text = format!(
        "{:?}\n{}\n{}\n",
        response.code,
        response.summary,
        response.next.as_deref().unwrap_or("-")
    );
    match &response.data {
        Some(data) => {
            let excerpt = &data.excerpt;
            let _ = write!(
                text,
                "{} {} {:?} {:?}\n{} chars {:x}\n{}\n{}",
                data.lines,
                data.bytes,
                data.excerpt_range,
                data.excerpt_ranges,
                excerpt.chars().count(),
                digest(excerpt),
                start_of(excerpt.lines().next()),
                start_of(excerpt.lines().last()),
            );
        }
        None => text.push('-'),
    }
    text
}

/// The first 40 characters of a line of the excerpt.
fn start_of(line: Option<&str>) -> String {
    line.unwrap_or("").chars().take(40).collect()
}

/// `count` lines of `width` characters: `N:` and the rest `x`.
fn wide_lines(count: usize, width: usize) -> Vec<u8> {
    (1..=count)
        .fold(String::new(), |mut text, n| {
            let label = format!("{n}:");
            let _ = writeln!(text, "{label}{}", "x".repeat(width - label.len()));
            text
        })
        .into_bytes()
}

#[test]
fn a_file_under_the_preview_limit_comes_back_whole() {
    assert_eq!(
        answer(b"alpha\nbeta\ngamma\n".to_vec(), None, None),
        "Ok\n\
        FILE f.txt (lines 1-3 of 3)\n\
        -\n\
        3 17 (1, 3) [(1, 3)]\n\
        25 chars 76aa9b74ecb2fae8\n\
        1: alpha\n\
        3: gamma"
    );
}

#[test]
fn a_file_over_the_preview_limit_with_no_range_is_its_head_and_tail() {
    assert_eq!(
        answer(lines(MAX_FILE_PREVIEW_LINES + 50).into_bytes(), None, None),
        "Truncated\n\
        FILE f.txt (showing 1-100, 251-300 of 300 lines, 2592 bytes)\n\
        The excerpt holds at most the first 100 and the last 50 of the file's 300 lines. Call `read` again with `start_line` and `end_line` for the part you need, at most 250 lines and 12000 characters at a time, starting with `start_line` 101 and `end_line` 250.\n\
        300 2592 (1, 300) [(1, 100), (251, 300)]\n\
        1956 chars c61dbeda0c0b4d6c\n\
        --- first 100 lines ---\n\
        300: line 300"
    );
}

#[test]
fn a_long_file_of_long_lines_names_the_head_it_shows() {
    assert_eq!(
        answer(wide_lines(MAX_FILE_PREVIEW_LINES + 10, 400), None, None),
        "Truncated\n\
        FILE f.txt (showing 1-22, 254-260 of 260 lines, 104260 bytes)\n\
        The excerpt holds at most the first 100 and the last 50 of the file's 260 lines. Call `read` again with `start_line` and `end_line` for the part you need, at most 250 lines and 12000 characters at a time, starting with `start_line` 23 and `end_line` 51.\n\
        260 104260 (1, 260) [(1, 22), (254, 260)]\n\
        12110 chars c688767a195b5240\n\
        --- first 22 lines (of the first 100; lo\n\
        260: 260:xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"
    );
}

#[test]
fn a_range_that_fits_is_those_lines() {
    assert_eq!(
        answer(lines(10).into_bytes(), Some(3), Some(5)),
        "Ok\n\
        FILE f.txt (lines 3-5 of 10)\n\
        -\n\
        10 71 (3, 5) [(3, 5)]\n\
        29 chars 9f2c2080c1baa9a7\n\
        3: line 3\n\
        5: line 5"
    );
}

#[test]
fn a_range_over_the_budget_stops_at_the_last_line_that_fits() {
    assert_eq!(
        answer(wide_lines(200, 200), Some(1), Some(200)),
        "Truncated\n\
        FILE f.txt (lines 1-58 of 200; asked 1-200, stopped at 12000 characters)\n\
        Lines 1 to 200 are more than 12000 characters, so the excerpt stops at line 58; lines 59 to 200 were not shown. Call `read` again with `start_line` 59 and `end_line` 116.\n\
        200 40200 (1, 58) [(1, 58)]\n\
        11880 chars 82655c33f68bb63d\n\
        1: 1:xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\n\
        58: 58:xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"
    );
}

#[test]
fn one_line_over_the_budget_alone_is_clamped_and_cut_with_the_shell() {
    assert_eq!(
        answer("x".repeat(MAX_EXCERPT_CHARS * 2).into_bytes(), Some(1), Some(1)),
        "Truncated\n\
        FILE f.txt (lines 1-1 of 1; excerpt capped, narrow the range)\n\
        Line 1 alone is more than 12000 characters, so `read` cannot show it whole and a narrower range does not exist. For the next part of it, run `head -n 1 '/w/f.txt' | tail -n 1 | head -c 11900 | tail -c 3000` with `bash`, then raise the `head -c` number by 3000 each time.\n\
        1 24000 (1, 1) []\n\
        12110 chars 7a0aad5dbe0ea949\n\
        1: xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\n\
        xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"
    );
}

#[test]
fn an_inverted_range_is_empty() {
    assert_eq!(
        answer(lines(10).into_bytes(), Some(5), Some(2)),
        "Ok\n\
        FILE f.txt (lines 5-2 of 10)\n\
        -\n\
        10 71 (5, 2) []\n\
        0 chars cbf29ce484222325\n\n"
    );
}

#[test]
fn a_start_past_the_end_is_the_last_line() {
    assert_eq!(
        answer(lines(10).into_bytes(), Some(50), Some(60)),
        "Ok\n\
        FILE f.txt (lines 10-10 of 10)\n\
        -\n\
        10 71 (10, 10) [(10, 10)]\n\
        11 chars 18ae1733ea8e4ff5\n\
        10: line 10\n\
        10: line 10"
    );
}

#[test]
fn bytes_that_are_not_utf8_are_an_error() {
    assert_eq!(
        answer(vec![b'a', 0xff, 0xfe, b'\n'], None, None),
        "Error\n\
        utf-8 decode\n\
        -\n\
        -"
    );
}
