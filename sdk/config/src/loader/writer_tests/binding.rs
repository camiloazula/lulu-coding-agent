//! The keyring entry says where its key may go: the two-process sequences of
//! the writer's mark rule (T1 to T4 and every two-step interleaving of two
//! processes), run with the mark rule's guarantee REMOVED. The "writer" here
//! saves each document as it is, mark and all (`persist_naive`: whatever mark
//! the process believes in lands in the file, the other process's changes
//! overwritten), so the file can say anything about which address a key
//! belongs to. A fresh start then hydrates from the file and the keyring, and
//! the key it holds must be one that was entered for the address the file
//! says: the binding alone keeps a key from the wrong server.

use super::*;
use crate::credentials::{
    hydrate_keys, store_provider_key, CredentialStore, ExposeSecret, KeyRefusal, MemoryStore,
};

/// Save `doc` as it is: the mark rule's merge is not applied.
fn persist_naive(home: &Home, cfg: &Config) {
    let yaml = serde_yaml::to_string(cfg).unwrap();
    std::fs::write(home.file(), yaml).unwrap();
}

/// The port of `Y`'s address in `doc`.
fn port_of(cfg: &Config) -> u16 {
    let url = cfg.providers[&named("Y")].base_url.clone().unwrap();
    url.trim_start_matches("http://localhost:")
        .trim_end_matches("/v1")
        .parse()
        .unwrap()
}

/// What a person enters at the address `doc` has: the key says which.
fn enter(store: &MemoryStore, cfg: &mut Config) {
    let label = SecretString::from(format!("key-for-{}", port_of(cfg)));
    store_provider_key(store, cfg, &named("Y"), label.clone()).unwrap();
    cfg.apply_key_change(&named("Y"), Some(label));
}

fn move_to(cfg: &mut Config, port: u16) {
    cfg.claim_key_mark(&named("Y"));
    cfg.provider_mut(&named("Y")).base_url = Some(format!("http://localhost:{port}/v1"));
}

/// A start of lulu now: the file and the keyring as they are. The key it holds
/// for `Y`, the port the file says, and why a saved key was not used.
fn boot(home: &Home, store: &MemoryStore) -> (Option<String>, u16, Option<KeyRefusal>) {
    let mut cfg = home.load();
    let outcome = hydrate_keys(&mut cfg, store);
    let held = cfg
        .held_keys
        .resolved_keys
        .get(&named("Y"))
        .map(|key| key.expose_secret().to_string());
    (
        held,
        port_of(&cfg),
        outcome.refused.first().map(|(_, refusal)| *refusal),
    )
}

/// The key a start holds is the one entered for the file's address, or none.
#[track_caller]
fn assert_sent_where_entered(home: &Home, store: &MemoryStore) -> Option<KeyRefusal> {
    let (held, port, refusal) = boot(home, store);
    if let Some(held) = held {
        assert_eq!(
            held,
            format!("key-for-{port}"),
            "a key entered for another address would be sent to :{port}"
        );
    }
    refusal
}

/// T1: this process sets its key at `:2`; another moves `Y` to `:3` and enters
/// its key; this process saves its older document (mark and all).
#[test]
fn t1_a_mark_that_outlives_the_key_it_was_for_does_not_send_it() {
    let (home, store) = (seeded_with_y(), MemoryStore::new());
    let mut mine = home.load();
    enter(&store, &mut mine);
    persist_naive(&home, &mine);

    let mut other = home.load();
    move_to(&mut other, 3);
    enter(&store, &mut other);
    persist_naive(&home, &other);

    mine.profile = Some("a".to_string());
    persist_naive(&home, &mine);
    // The file says :2, marked; the keyring holds the key entered for :3.
    assert_eq!(boot(&home, &store).1, 2);
    assert_eq!(
        assert_sent_where_entered(&home, &store),
        Some(KeyRefusal::OtherAddress)
    );
}

/// T2: the person moves `Y` (and its key) from `:2` to `:3` in one process; a
/// stale process enters another key at `:2`; the first process saves anything.
#[test]
fn t2_a_re_pointed_provider_does_not_get_the_key_a_stale_process_entered() {
    let (home, store) = (seeded_with_y(), MemoryStore::new());
    let mut setter = home.load();
    enter(&store, &mut setter);
    persist_naive(&home, &setter);
    let (mut mover, mut stale) = (home.load(), home.load());

    move_to(&mut mover, 3);
    persist_naive(&home, &mover);
    enter(&store, &mut stale);
    persist_naive(&home, &stale);

    mover.profile = Some("a".to_string());
    persist_naive(&home, &mover);
    // The file says :3 (marked); the key at the keyring was entered for :2.
    assert_eq!(boot(&home, &store).1, 3);
    assert_eq!(
        assert_sent_where_entered(&home, &store),
        Some(KeyRefusal::OtherAddress)
    );
}

/// T3: this process has had `Y` at `:2`, `:3` and back; another re-points it to
/// `:3` and enters its key; this process saves anything.
#[test]
fn t3_addresses_given_earlier_are_no_licence() {
    let (home, store) = (seeded_with_y(), MemoryStore::new());
    let mut mine = home.load();
    enter(&store, &mut mine);
    persist_naive(&home, &mine);
    for port in [3, 2] {
        move_to(&mut mine, port);
        persist_naive(&home, &mine);
    }
    let mut other = home.load();
    move_to(&mut other, 3);
    enter(&store, &mut other);
    persist_naive(&home, &other);

    mine.profile = Some("a".to_string());
    persist_naive(&home, &mine);
    assert_eq!(boot(&home, &store).1, 2);
    assert_eq!(
        assert_sent_where_entered(&home, &store),
        Some(KeyRefusal::OtherAddress)
    );
}

/// T4: two stale processes create `Y` with a key each, for different addresses;
/// the first saves again after the second.
#[test]
fn t4_two_creations_with_a_key_each() {
    let (home, store) = (seeded(), MemoryStore::new());
    let (mut first, mut second) = (home.load(), home.load());
    first.add_provider(named("Y"), section_at(2));
    enter(&store, &mut first);
    persist_naive(&home, &first);
    second.add_provider(named("Y"), section_at(3));
    enter(&store, &mut second);
    persist_naive(&home, &second);
    // The file says :3 (the second's), the key was entered at :3: sent.
    assert_eq!(assert_sent_where_entered(&home, &store), None);
    assert_eq!(boot(&home, &store).0.as_deref(), Some("key-for-3"));

    first.profile = Some("a".to_string());
    persist_naive(&home, &first);
    // Now the file says :2 (marked) and the keyring holds :3's key.
    assert_eq!(boot(&home, &store).1, 2);
    assert_eq!(
        assert_sent_where_entered(&home, &store),
        Some(KeyRefusal::OtherAddress)
    );
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Load,
    Enter,
    MoveTo(u16),
    Save,
}

struct Process {
    script: Vec<Step>,
    next: usize,
    doc: Option<Config>,
}

impl Process {
    fn new(script: &[Step]) -> Self {
        Self {
            script: script.to_vec(),
            next: 0,
            doc: None,
        }
    }

    fn step(&mut self, home: &Home, store: &MemoryStore, writer: fn(&Home, &mut Config)) {
        let step = self.script[self.next];
        self.next += 1;
        match (step, self.doc.as_mut()) {
            (Step::Load, _) => self.doc = Some(home.load()),
            (Step::Enter, Some(doc)) => enter(store, doc),
            (Step::MoveTo(port), Some(doc)) => move_to(doc, port),
            (Step::Save, Some(doc)) => writer(home, doc),
            (_, None) => unreachable!("every script loads first"),
        }
    }
}

/// Every two-step script of the actions two processes can take on `Y`, each
/// after loading the file, run against every way the two can interleave.
fn every_two_process_run(writer: fn(&Home, &mut Config)) -> (usize, usize) {
    let actions = [Step::Enter, Step::MoveTo(3), Step::MoveTo(2), Step::Save];
    let scripts: Vec<Vec<Step>> = actions
        .iter()
        .flat_map(|first| {
            actions
                .iter()
                .map(move |second| vec![Step::Load, *first, *second])
        })
        .collect();
    let home = seeded_with_y();
    let seed = std::fs::read_to_string(home.file()).unwrap();
    let (mut runs, mut refused) = (0, 0);
    for script_a in &scripts {
        for script_b in &scripts {
            // Which of the six slots are the first process's.
            for mask in 0u32..64 {
                if mask.count_ones() != 3 {
                    continue;
                }
                std::fs::write(home.file(), &seed).unwrap();
                let store = MemoryStore::new();
                let (mut process_a, mut process_b) =
                    (Process::new(script_a), Process::new(script_b));
                for slot in 0..6 {
                    if mask & (1 << slot) != 0 {
                        process_a.step(&home, &store, writer);
                    } else {
                        process_b.step(&home, &store, writer);
                    }
                }
                runs += 1;
                if assert_sent_where_entered(&home, &store).is_some() {
                    refused += 1;
                }
            }
        }
    }
    (runs, refused)
}

/// No interleaving of two processes, saving as naively as can be, leaves a
/// start holding a key for an address it was not entered for. (The run counts
/// show the sequences reach the dangerous states: a start is refused a key in
/// some of them.)
#[test]
fn no_two_processes_send_a_key_where_it_was_not_entered_even_without_the_mark_rule() {
    let (runs, refused) = every_two_process_run(|home, doc| persist_naive(home, doc));
    assert_eq!(runs, 16 * 16 * 20);
    assert!(
        refused > 0,
        "the naive writer never reached a mismatch: the model is not testing anything"
    );
}

/// The same with the real writer: the mark rule and the binding together.
#[test]
fn no_two_processes_send_a_key_where_it_was_not_entered_with_the_mark_rule() {
    let (runs, _) = every_two_process_run(persist);
    assert_eq!(runs, 16 * 16 * 20);
}

/// A recorded address that differs in spelling only is the same address: the
/// entry written for `http://localhost:2/v1` is used when the file says the
/// same place spelled differently, and not for another place.
#[test]
fn a_respelled_address_still_matches_the_recorded_one() {
    let (home, store) = (seeded_with_y(), MemoryStore::new());
    let mut mine = home.load();
    enter(&store, &mut mine);
    persist_naive(&home, &mine);

    for spelling in [
        "http://localhost:2/v1/",
        "HTTP://LOCALHOST:2/v1",
        "http://localhost:2/v1//",
    ] {
        let mut cfg = home.load();
        cfg.providers.get_mut(&named("Y")).unwrap().base_url = Some(spelling.to_string());
        hydrate_keys(&mut cfg, &store);
        assert_eq!(
            cfg.held_keys.resolved_keys[&named("Y")].expose_secret(),
            "key-for-2",
            "{spelling}"
        );
    }
    let mut elsewhere = home.load();
    elsewhere.providers.get_mut(&named("Y")).unwrap().base_url =
        Some("http://localhost:2/v2".to_string());
    let outcome = hydrate_keys(&mut elsewhere, &store);
    assert!(elsewhere.held_keys.resolved_keys.is_empty());
    assert_eq!(outcome.refused, [(named("Y"), KeyRefusal::OtherAddress)]);
}

/// The entry is the keyring's, so it is also what a plain `set` of an old or
/// damaged value leaves: refused, never used.
#[test]
fn an_unbound_entry_is_never_used() {
    let (home, store) = (seeded_with_y(), MemoryStore::new());
    let mut mine = home.load();
    mine.apply_key_change(&named("Y"), Some(SecretString::from("sk-bare".to_string())));
    persist_naive(&home, &mine);
    store
        .set("provider:Y", &SecretString::from("sk-bare".to_string()))
        .unwrap();
    let (held, _, refusal) = boot(&home, &store);
    assert_eq!(held, None);
    assert_eq!(refusal, Some(KeyRefusal::Unreadable));
}
