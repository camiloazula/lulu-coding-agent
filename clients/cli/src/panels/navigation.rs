//! Selection navigation shared by list panels.

use crossterm::event::{KeyCode, KeyEvent};

pub(crate) fn handle_arrow_navigation(key: KeyEvent, idx: &mut usize, n: usize) -> bool {
    if n == 0 {
        return false;
    }
    if key.code == KeyCode::Up {
        if *idx > 0 {
            *idx -= 1;
        }
        return true;
    }
    if key.code == KeyCode::Down {
        if *idx + 1 < n {
            *idx += 1;
        }
        return true;
    }
    if key.code == KeyCode::Home {
        *idx = 0;
        return true;
    }
    if key.code == KeyCode::End {
        *idx = n - 1;
        return true;
    }
    false
}

/// Like [`handle_arrow_navigation`], but skips rows for which `selectable`
/// returns false (e.g. section headers). Up/Down move to the nearest
/// selectable row in that direction; at a boundary — when there is no further
/// selectable row — `idx` stays put, so the cursor never lands on a
/// non-selectable row or scrolls off the list. Home/End jump to the first/last
/// selectable row. Returns true if `key` was a navigation key.
pub(crate) fn handle_arrow_navigation_skip(
    key: KeyEvent,
    idx: &mut usize,
    n: usize,
    selectable: impl Fn(usize) -> bool,
) -> bool {
    if n == 0 {
        return false;
    }
    match key.code {
        KeyCode::Up | KeyCode::Down => {
            let step: isize = if key.code == KeyCode::Up { -1 } else { 1 };
            let mut i = *idx as isize + step;
            while i >= 0 && i < n as isize {
                if selectable(i as usize) {
                    *idx = i as usize;
                    break;
                }
                i += step;
            }
            // No selectable row further in that direction → stay put.
            true
        }
        KeyCode::Home => {
            if let Some(i) = (0..n).find(|&i| selectable(i)) {
                *idx = i;
            }
            true
        }
        KeyCode::End => {
            if let Some(i) = (0..n).rev().find(|&i| selectable(i)) {
                *idx = i;
            }
            true
        }
        _ => false,
    }
}
