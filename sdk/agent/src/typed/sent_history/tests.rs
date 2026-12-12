use super::*;

/// The text `↑` or `↓` landed on, `None` for nothing and `""` for the
/// present.
fn older_text(history: &mut SentHistory<u32>) -> Option<String> {
    history.older().map(|recalled| recalled.text.to_owned())
}

fn newer_text(history: &mut SentHistory<u32>) -> Option<String> {
    history.newer().map(|newer| match newer {
        Newer::Entry(recalled) => recalled.text.to_owned(),
        Newer::Present => String::new(),
    })
}

fn texts(count: usize) -> impl Iterator<Item = String> {
    (0..count).map(|n| format!("prompt {n}"))
}

/// `↑` walks back and stays on the oldest, `↓` walks forward and past the
/// newest lands on the present, and neither does anything out of place.
#[test]
fn history_walks_back_and_forth_and_ends_on_the_present() {
    let mut history = SentHistory::<u32>::new();
    assert_eq!(older_text(&mut history), None, "nothing sent yet");
    assert_eq!(newer_text(&mut history), None, "not browsing");
    history.record("first");
    history.record("second");
    assert_eq!(older_text(&mut history).as_deref(), Some("second"));
    assert_eq!(history.browsing(), Some(0));
    assert_eq!(older_text(&mut history).as_deref(), Some("first"));
    assert_eq!(
        older_text(&mut history).as_deref(),
        Some("first"),
        "the oldest stays"
    );
    assert_eq!(history.browsing(), Some(1));
    assert_eq!(newer_text(&mut history).as_deref(), Some("second"));
    assert_eq!(history.newer(), Some(Newer::Present), "past the newest");
    assert_eq!(history.browsing(), None);
    assert_eq!(newer_text(&mut history), None, "the walk stopped");
}

#[test]
fn empty_text_and_a_repeat_of_the_newest_are_not_kept() {
    let mut history = SentHistory::<u32>::new();
    history.record("");
    assert!(history.is_empty());
    history.record("same");
    history.record("same");
    history.record("other");
    history.record("same");
    assert_eq!(history.entries(), ["same", "other", "same"]);
}

#[test]
fn a_send_stops_the_walk_even_when_nothing_is_kept() {
    let mut history = SentHistory::<u32>::new();
    history.record("first");
    history.older();
    history.record("");
    assert_eq!(history.browsing(), None);
    history.older();
    history.stop_browsing();
    assert_eq!(history.browsing(), None);
}

#[test]
fn a_saved_sessions_prompts_seed_by_the_same_rules() {
    let mut history = SentHistory::<u32>::new();
    history.record("before");
    history.older();
    history.seed(["a", "", "a", "b", "b"].map(String::from));
    assert_eq!(history.entries(), ["before", "a", "b"]);
    assert_eq!(history.browsing(), None, "seeding stops the walk");
    assert_eq!(
        older_text(&mut history).as_deref(),
        Some("b"),
        "newest first"
    );
}

/// The TUI's `recalling_a_history_entry_brings_its_images_back_once`: the
/// attachments come back with every recall of their entry.
#[test]
fn a_recalled_entry_brings_its_attachments() {
    let mut history = SentHistory::new();
    history.keep_attachments("look [Image #4]", vec![4]);
    assert_eq!(history.entries(), ["look [Image #4]"]);
    assert!(history.has_attachments());
    history.record("plain");
    let recalled = history.older().unwrap();
    assert_eq!((recalled.text, recalled.attachments), ("plain", &[][..]));
    let recalled = history.older().unwrap();
    assert_eq!(
        (recalled.text, recalled.attachments),
        ("look [Image #4]", &[4][..])
    );
    let Some(Newer::Entry(recalled)) = history.newer() else {
        panic!("one newer entry");
    };
    assert_eq!(recalled.attachments, &[] as &[u32]);
}

#[test]
fn attachments_join_an_existing_entry_and_do_not_stop_the_walk() {
    let mut history = SentHistory::new();
    history.record("look");
    history.record("later");
    history.older();
    history.keep_attachments("look", vec![1, 2]);
    history.keep_attachments("later", Vec::new());
    assert_eq!(history.entries(), ["look", "later"], "no entry added");
    assert_eq!(history.browsing(), Some(0));
    assert_eq!(history.older().unwrap().attachments, &[1, 2]);
    assert!(!SentHistory::<u32>::new().has_attachments());
}

/// The TUI's `the_history_cap_forgets_the_images_of_the_entries_it_drops`.
#[test]
fn the_cap_drops_the_oldest_and_the_attachments_no_entry_has() {
    let mut history = SentHistory::new();
    history.keep_attachments("look [Image #4]", vec![4]);
    history.seed(texts(SENT_HISTORY_CAP));
    assert_eq!(history.entries().len(), SENT_HISTORY_CAP);
    assert!(!history
        .entries()
        .iter()
        .any(|entry| entry == "look [Image #4]"));
    assert!(!history.has_attachments());
    assert_eq!(
        history.entries().first().map(String::as_str),
        Some("prompt 0")
    );

    history.record("one more");
    assert_eq!(history.entries().len(), SENT_HISTORY_CAP);
    assert_eq!(
        history.entries().first().map(String::as_str),
        Some("prompt 1")
    );
    history.keep_attachments("new", vec![9]);
    assert_eq!(history.entries().len(), SENT_HISTORY_CAP);
    assert_eq!(history.entries().last().map(String::as_str), Some("new"));
    assert!(history.has_attachments(), "the newest entry keeps them");
}

/// Seeding caps once, after every prompt is in: an entry seeded again before
/// the end keeps its attachments.
#[test]
fn seeding_caps_once_at_the_end() {
    let mut history = SentHistory::new();
    history.keep_attachments("look", vec![4]);
    history.seed(texts(SENT_HISTORY_CAP).chain([String::from("look")]));
    assert_eq!(history.entries().last().map(String::as_str), Some("look"));
    assert!(history.has_attachments());
}
