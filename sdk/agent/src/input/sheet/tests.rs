use super::*;

/// A row as the tests need one: an id, its words, and whether the cursor
/// stops on it, the focus rests on it and it is in use.
#[derive(Debug, Clone)]
struct TestRow {
    id: &'static str,
    words: Vec<&'static str>,
    cursor: bool,
    holds: bool,
    chosen: bool,
}

impl TestRow {
    fn new(id: &'static str, words: &[&'static str]) -> Self {
        Self {
            id,
            words: words.to_vec(),
            cursor: true,
            holds: true,
            chosen: false,
        }
    }

    /// Neither the cursor nor the focus stops on it (a heading).
    fn inert(mut self) -> Self {
        self.cursor = false;
        self.holds = false;
        self
    }

    /// The cursor passes it, but a click may name it (a locked row).
    fn locked(mut self) -> Self {
        self.cursor = false;
        self
    }

    fn chosen(mut self) -> Self {
        self.chosen = true;
        self
    }
}

impl ListRow for TestRow {
    fn id(&self) -> &str {
        self.id
    }

    fn filter_words(&self) -> Vec<&str> {
        self.words.clone()
    }

    fn takes_cursor(&self) -> bool {
        self.cursor
    }

    fn holds_focus(&self) -> bool {
        self.holds
    }

    fn is_chosen(&self) -> bool {
        self.chosen
    }
}

/// A row with the default [`ListRow::holds_focus`] and
/// [`ListRow::is_chosen`].
struct PlainRow(&'static str);

impl ListRow for PlainRow {
    fn id(&self) -> &str {
        self.0
    }

    fn filter_words(&self) -> Vec<&str> {
        vec![self.0]
    }

    fn takes_cursor(&self) -> bool {
        true
    }
}

fn fruit() -> List<TestRow> {
    List::new(
        vec![
            TestRow::new("apple", &["Apple", "a red fruit"]),
            TestRow::new("banana", &["Banana", "Yellow"]),
            TestRow::new("cherry", &["Cherry", "stone fruit"]),
        ],
        Filtering::Words,
    )
}

fn ids(rows: &[&TestRow]) -> Vec<&'static str> {
    rows.iter().map(|row| row.id).collect()
}

fn type_text(list: &mut List<TestRow>, text: &str) {
    for ch in text.chars() {
        assert!(list.edit_filter(FieldEdit::Insert(ch)));
    }
}

fn focus(list: &List<TestRow>) -> Option<&'static str> {
    list.focused().map(|row| row.id)
}

/// The query is trimmed and lower-cased, and any of a row's words may hold
/// it: a space at the end narrows nothing until a word follows it.
#[test]
fn the_filter_matches_any_word_trimmed_and_in_any_case() {
    let mut list = fruit();
    assert_eq!(ids(&list.shown()), ["apple", "banana", "cherry"]);
    type_text(&mut list, "FRUIT");
    assert_eq!(ids(&list.shown()), ["apple", "cherry"]);
    type_text(&mut list, " ");
    assert_eq!(list.filter().text(), "FRUIT ");
    assert_eq!(ids(&list.shown()), ["apple", "cherry"], "trimmed");
    assert!(list.paste_into_filter("x\n"));
    assert_eq!(list.filter().text(), "FRUIT x", "a paste drops controls");
    assert!(list.shown().is_empty());
    list.set_filtering(Filtering::Off);
    assert_eq!(list.filter().text(), "", "off empties the filter");
}

#[test]
fn without_a_filter_letters_do_nothing_and_every_row_shows() {
    let mut list = fruit();
    list.set_filtering(Filtering::Off);
    assert!(!list.edit_filter(FieldEdit::Insert('z')));
    assert!(!list.paste_into_filter("zz"));
    assert_eq!(list.filter().text(), "");
    assert_eq!(list.filtering(), Filtering::Off);
    assert_eq!(list.shown().len(), 3);
}

#[test]
fn an_owner_filtered_list_shows_every_row_it_is_given() {
    let mut list = fruit();
    list.set_filtering(Filtering::Owner);
    type_text(&mut list, "zzz");
    assert_eq!(list.filter().text(), "zzz");
    assert_eq!(list.shown().len(), 3);
    list.set_rows(vec![TestRow::new("date", &["Date"])]);
    assert_eq!(ids(&list.shown()), ["date"]);
    assert_eq!(list.rows().len(), 1);
}

/// The named row while it is shown and holds the focus; else the first
/// shown row the cursor stops on; else the first that holds the focus.
#[test]
fn the_focus_rests_on_its_row_or_falls_to_the_first_it_can() {
    let mut list = List::new(
        vec![
            TestRow::new("heading", &["Fruit"]).inert(),
            TestRow::new("locked", &["Locked fig"]).locked(),
            TestRow::new("apple", &["Apple"]),
            TestRow::new("banana", &["Banana"]),
        ],
        Filtering::Words,
    );
    assert_eq!(list.focus_name(), None);
    assert_eq!(
        focus(&list),
        Some("apple"),
        "nothing named: the first cursor row"
    );
    list.name_focus(Some("banana"));
    assert_eq!(focus(&list), Some("banana"));
    list.name_focus(Some("locked"));
    assert_eq!(
        focus(&list),
        Some("locked"),
        "a click may name a locked row"
    );
    list.name_focus(Some("heading"));
    assert_eq!(focus(&list), Some("apple"), "a heading never holds it");
    list.name_focus(Some("gone"));
    assert_eq!(focus(&list), Some("apple"));
    assert_eq!(list.focus_name(), Some("gone"), "named as given");
    type_text(&mut list, "fig");
    assert_eq!(
        focus(&list),
        Some("locked"),
        "no cursor row: one that holds it"
    );
    list.edit_filter(FieldEdit::Backspace);
    list.edit_filter(FieldEdit::Backspace);
    type_text(&mut list, "ruit");
    assert_eq!(focus(&list), None, "only the heading is shown");
}

/// Pinning names the row the focus resolves to; with nothing shown the
/// name stays, so clearing the filter brings the focus back.
#[test]
fn pinning_names_the_resolved_row_and_keeps_the_name_when_none_is_shown() {
    let mut list = fruit();
    list.name_focus(Some("cherry"));
    type_text(&mut list, "zzz");
    list.pin_focus();
    assert_eq!(list.focus_name(), Some("cherry"), "nothing shown");
    for _ in 0..3 {
        list.edit_filter(FieldEdit::Backspace);
    }
    assert_eq!(focus(&list), Some("cherry"));
    type_text(&mut list, "yellow");
    list.pin_focus();
    assert_eq!(list.focus_name(), Some("banana"), "the row it fell to");
}

#[test]
fn moving_stops_at_both_ends_and_names_a_row_only_when_it_moves() {
    let mut list = fruit();
    assert!(!list.move_focus(-1), "at the top");
    assert_eq!(
        list.focus_name(),
        None,
        "a move that goes nowhere names none"
    );
    assert!(list.move_focus(1));
    assert_eq!(list.focus_name(), Some("banana"));
    assert!(list.move_focus(5));
    assert_eq!(list.focus_name(), Some("cherry"), "stops at the end");
    assert!(!list.move_focus(1));
    assert!(list.move_focus(-2));
    assert_eq!(list.focus_name(), Some("apple"));
    assert!(!List::<TestRow>::new(Vec::new(), Filtering::Words).move_focus(1));
}

/// A named row the cursor does not stop on (a locked row, clicked) moves
/// from the first cursor row; the cursor skips rows it does not stop on.
#[test]
fn moving_from_a_row_outside_the_cursor_order_starts_at_the_first() {
    let mut list = List::new(
        vec![
            TestRow::new("locked", &["Locked"]).locked(),
            TestRow::new("apple", &["Apple"]),
            TestRow::new("heading", &["Heading"]).inert(),
            TestRow::new("banana", &["Banana"]),
            TestRow::new("cherry", &["Cherry"]),
        ],
        Filtering::Words,
    );
    assert_eq!(ids(&list.cursor_rows()), ["apple", "banana", "cherry"]);
    list.name_focus(Some("locked"));
    assert!(list.move_focus(1));
    assert_eq!(list.focus_name(), Some("banana"), "from apple, one down");
    list.name_focus(Some("locked"));
    assert!(list.move_focus(-1));
    assert_eq!(
        list.focus_name(),
        Some("apple"),
        "the first: not the row named"
    );
}

#[test]
fn the_chosen_row_is_found_shown_or_not() {
    let mut list = List::new(
        vec![
            TestRow::new("apple", &["Apple"]),
            TestRow::new("banana", &["Banana"]).chosen(),
        ],
        Filtering::Words,
    );
    type_text(&mut list, "apple");
    assert_eq!(list.chosen().map(|row| row.id), Some("banana"));
    assert!(fruit().chosen().is_none());
}

#[test]
fn a_row_holds_the_focus_where_the_cursor_stops_and_is_not_chosen_by_default() {
    let mut list = List::new(vec![PlainRow("one"), PlainRow("two")], Filtering::Words);
    assert!(list.chosen().is_none());
    list.name_focus(Some("two"));
    assert_eq!(list.focused().map(ListRow::id), Some("two"));
    assert!(list.edit_filter(FieldEdit::Insert('o')));
    assert_eq!(list.shown().len(), 2);
}
