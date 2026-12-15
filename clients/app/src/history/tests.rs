//! The window's history: visits, back and forward, forgetting entries, and its cap.

use super::*;

fn walked(entries: &[char], at: usize) -> History<char> {
    History {
        entries: entries.to_vec(),
        at,
    }
}

#[test]
fn a_visit_goes_after_the_cursor_and_drops_what_was_ahead() {
    let mut history = walked(&['A', 'B', 'C'], 1);
    history.visit('D');
    assert_eq!(history, walked(&['A', 'B', 'D'], 2));
    assert!(!history.can_go(Way::Forward));
}

#[test]
fn visiting_the_entry_in_front_adds_nothing() {
    let mut history = History::new();
    history.visit('A');
    history.visit('A');
    assert_eq!(history, walked(&['A'], 0));
    history.visit('B');
    history.visit('B');
    assert_eq!(history, walked(&['A', 'B'], 1));
}

#[test]
fn back_and_forward_move_the_cursor_and_stop_at_the_ends() {
    let mut history = walked(&['A', 'B', 'C'], 2);
    assert_eq!(history.walk(Way::Forward), None);
    assert_eq!(history.walk(Way::Back), Some('B'));
    assert_eq!(history.walk(Way::Back), Some('A'));
    assert_eq!(history.walk(Way::Back), None);
    assert!(!history.can_go(Way::Back));
    assert!(history.can_go(Way::Forward));
    assert_eq!(history.walk(Way::Forward), Some('B'));
    assert_eq!(history.current(), Some(&'B'));
}

#[test]
fn forgetting_an_entry_takes_every_visit_of_it_and_joins_its_neighbours() {
    let mut history = walked(&['A', 'B', 'A'], 2);
    history.forget(&['B']);
    assert_eq!(history, walked(&['A'], 0));
}

#[test]
fn the_cursor_stays_on_its_entry_when_others_are_forgotten() {
    let mut history = walked(&['A', 'B', 'A', 'C'], 3);
    history.forget(&['B']);
    assert_eq!(history, walked(&['A', 'C'], 1));
    assert_eq!(history.current(), Some(&'C'));
}

#[test]
fn forgetting_the_entry_in_front_falls_back_to_the_one_before_else_the_first_after() {
    let mut history = walked(&['A', 'B', 'C'], 1);
    history.forget(&['B']);
    assert_eq!(history, walked(&['A', 'C'], 0));

    let mut history = walked(&['A', 'B', 'C'], 1);
    history.forget(&['A', 'B']);
    assert_eq!(history, walked(&['C'], 0));
}

#[test]
fn forgetting_everything_leaves_nowhere_to_go() {
    let mut history = walked(&['A', 'B'], 1);
    history.forget(&['A', 'B']);
    assert!(history.is_empty());
    assert_eq!(history.current(), None);
    assert!(!history.can_go(Way::Back));
    assert!(!history.can_go(Way::Forward));
    assert_eq!(history.walk(Way::Back), None);
}

#[test]
fn the_history_keeps_its_newest_entries_up_to_the_cap() {
    let mut history = History::new();
    for entry in 0..CAP + 5 {
        history.visit(entry);
    }
    assert_eq!(history.len(), CAP);
    assert_eq!(history.current(), Some(&(CAP + 4)));
    assert_eq!(history.walk(Way::Back), Some(CAP + 3));
    let mut back = 0;
    while history.walk(Way::Back).is_some() {
        back += 1;
    }
    assert_eq!(back, CAP - 2);
    assert_eq!(history.current(), Some(&5));
}
