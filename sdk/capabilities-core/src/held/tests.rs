//! A held call: its kind, each kind's notice, a guide hold's files, and the bounded texts.

use super::*;

#[test]
fn an_unknown_kind_reads_as_none_and_a_known_one_as_itself() {
    #[derive(serde::Deserialize)]
    struct Rec {
        #[serde(default, deserialize_with = "lenient")]
        held: Option<Held>,
    }
    let read = |text: &str| serde_json::from_str::<Rec>(text).unwrap().held;
    assert_eq!(read(r#"{"held":"repeated"}"#), Some(Held::Repeated));
    assert_eq!(read(r#"{"held":"a_ninth_kind"}"#), None);
    // The guide hold carries its files (a text this process made a hold
    // for; a recorded one it never made reads as no file), and is still
    // read as the bare
    // word an older build recorded.
    let made = GuideFiles::new("AGENTS.md");
    assert_eq!(
        read(r#"{"held":{"guide_first":"AGENTS.md"}}"#),
        Some(Held::GuideFirst(made))
    );
    assert_eq!(
        read(r#"{"held":{"guide_first":"never-made/AGENTS.md"}}"#),
        Some(Held::GuideFirst(GuideFiles::none())),
        "an old record takes no slot"
    );
    assert_eq!(
        read(r#"{"held":"guide_first"}"#),
        Some(Held::GuideFirst(GuideFiles::none()))
    );
    assert_eq!(read(r#"{"held":null}"#), None);
    assert_eq!(read("{}"), None);
}

#[test]
fn every_kind_has_its_own_notice_for_a_person() {
    let notices: std::collections::HashSet<_> = Held::ALL.into_iter().map(Held::notice).collect();
    assert_eq!(notices.len(), Held::ALL.len());
    for held in Held::ALL {
        let notice = held.notice();
        assert!(notice.starts_with("lulu held this "), "{notice}");
        // Written for the person, not the model: no instruction to it.
        assert!(!notice.contains("Answer with"), "{notice}");
        assert!(!notice.contains("make the change"), "{notice}");
    }
}

/// The guide hold names the files it waits for, and the kinds that ask for
/// a read are the two that can be merged.
#[test]
fn a_guide_hold_names_its_files() {
    let held = Held::GuideFirst(GuideFiles::new("AGENTS.md and web/AGENTS.md"));
    assert_eq!(
        held.notice(),
        "lulu held this change: the model had not read AGENTS.md and web/AGENTS.md yet"
    );
    assert_eq!(
        Held::GuideFirst(GuideFiles::none()).notice(),
        "lulu held this change: the model had not read the project guide yet"
    );
    assert!(held.asks_for_a_read() && Held::ReadFirst.asks_for_a_read());
    assert!(!Held::Repeated.asks_for_a_read());
    assert!(held.same_kind(Held::GuideFirst(GuideFiles::none())));
    assert!(!held.same_kind(Held::ReadFirst));
    // The same text is the same hold, and it round-trips.
    assert_eq!(
        held,
        Held::GuideFirst(GuideFiles::new("AGENTS.md and web/AGENTS.md"))
    );
    let json = serde_json::to_string(&held).unwrap();
    assert_eq!(serde_json::from_str::<Held>(&json).unwrap(), held);
}

/// A process that is fed guide names without end keeps a bounded few
/// texts: past the bound a hold names no file, and a long name is cut.
#[test]
fn the_texts_a_process_keeps_are_bounded() {
    let long = "é".repeat(500);
    let kept = Kept::new();
    let text = kept.keep(&long, 3);
    assert!(text.len() <= GuideFiles::LONGEST && text.chars().all(|ch| ch == 'é'));
    assert_eq!(kept.keep("a/AGENTS.md", 3), "a/AGENTS.md");
    assert_eq!(kept.keep("b/AGENTS.md", 3), "b/AGENTS.md");
    // Past the bound a new text is none, a kept one is still itself.
    assert_eq!(kept.keep("c/AGENTS.md", 3), "");
    assert_eq!(kept.keep("a/AGENTS.md", 3), "a/AGENTS.md");
    assert_eq!(kept.keep("", 3), "");
    // Reading a recorded text takes no slot and finds only what is kept.
    assert_eq!(kept.find("a/AGENTS.md"), "a/AGENTS.md");
    assert_eq!(kept.find("never-kept/AGENTS.md"), "");
    assert_eq!(kept.keep("a/AGENTS.md", 3), "a/AGENTS.md");
}

/// The byte lengths `cut` leaves of `count` `a`s, a character and eight
/// `b`s, for a two-, a three- and a four-byte character and each `count`
/// from `from` to `to`: somewhere in the range the character goes across the
/// cut, and somewhere it ends at it.
fn kept(cut: impl Fn(&str) -> usize, from: usize, to: usize) -> String {
    ["é", "€", "😀"]
        .iter()
        .map(|character| {
            let lengths: Vec<String> = (from..=to)
                .map(|count| {
                    let text = format!("{}{character}bbbbbbbb", "a".repeat(count));
                    cut(&text).to_string()
                })
                .collect();
            format!("{character} {}", lengths.join(" "))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A guide hold's files longer than [`GuideFiles::LONGEST`] are kept cut
/// before a character across the cut.
#[test]
fn kept_files_are_cut_before_a_character_across_the_cut() {
    assert_eq!(
        kept(|text| Kept::new().keep(text, 1).len(), 396, 400),
        "é 400 400 400 399 400, € 400 400 398 399 400, 😀 400 397 398 399 400"
    );
}
