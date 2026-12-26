//! Each form of `/plugins`: what it reads, refuses, writes and removes.

use std::fmt::Write as _;

use sha2::{Digest as _, Sha256};

use super::*;

pub(super) fn refused(step: PluginFormNext) -> String {
    let PluginFormNext::Refuse(words) = step else {
        panic!("expected a refusal, got {step:?}");
    };
    words
}

#[test]
fn the_forms_of_plugins_are_read_and_anything_else_is_the_filter() {
    assert_eq!(ops::parse(""), Command::Open(String::new()));
    assert_eq!(ops::parse("  "), Command::Open(String::new()));
    assert_eq!(ops::parse("reload"), Command::Reload);
    assert_eq!(ops::parse("RELOAD"), Command::Reload);
    assert_eq!(ops::parse("reload now"), Command::Usage);
    assert_eq!(ops::parse("note"), Command::Open("note".to_owned()));
    assert_eq!(
        ops::parse("two words"),
        Command::Open("two words".to_owned())
    );
    assert_eq!(ops::parse("on notes"), switch("notes", true));
    assert_eq!(ops::parse("off notes"), switch("notes", false));
    assert_eq!(ops::parse("trust notes"), trust("notes", true));
    assert_eq!(ops::parse("untrust notes"), trust("notes", false));
    assert_eq!(ops::parse("remove notes"), remove("notes"));
    for malformed in ["on", "off a b", "trust", "untrust a b", "remove"] {
        assert_eq!(ops::parse(malformed), Command::Usage, "{malformed}");
    }
}

#[test]
fn open_and_usage_change_nothing() {
    let fixture = Fx::new();
    let cfg = config();
    assert_eq!(
        fixture.run(Command::Open("note".to_owned()), &cfg),
        PluginFormNext::Open("note".to_owned())
    );
    assert_eq!(refused(fixture.run(Command::Usage, &cfg)), ops::USAGE);
}

#[test]
fn every_form_refuses_a_name_no_plugin_has() {
    let fixture = Fx::new();
    let cfg = config();
    for command in [
        switch("nope", true),
        switch("nope", false),
        trust("nope", true),
        trust("nope", false),
        remove("nope"),
    ] {
        assert_eq!(
            refused(fixture.run(command, &cfg)),
            ops::unknown("nope"),
            "nothing is listed"
        );
    }
}

/// A global plugin is always trusted: there is no pin to give or take, and
/// the form says so.
#[test]
fn a_global_plugin_cannot_be_trusted_or_untrusted() {
    let fixture = Fx::new();
    fixture.skill_plugin(false, "global-one");
    let cfg = config();
    let words = refused(fixture.run(trust("global-one", true), &cfg));
    assert!(words.contains("always trusted"), "{words}");
    let words = refused(fixture.run(trust("global-one", false), &cfg));
    assert!(
        words.contains("always trusted") && words.contains("cannot be untrusted"),
        "{words}"
    );
}

/// A project plugin a global one shadows does nothing and cannot be switched;
/// a name lands on the plugin that runs, the global one.
#[test]
fn a_shadowed_plugin_cannot_be_switched() {
    let fixture = Fx::new();
    let global = fixture.skill_plugin(false, "twin");
    fixture.skill_plugin(true, "twin");
    let cfg = config();

    let found = fixture.found(&cfg);
    let shadowed = found
        .iter()
        .find(|entry| matches!(entry.discovered, Discovered::Shadowed))
        .expect("the project twin is shadowed");
    assert_eq!(shadowed.scope, Scope::Project);
    for on in [true, false] {
        let words = ops::switch_found(shadowed, on).unwrap_err().to_string();
        assert!(words.contains("shadowed by a global plugin"), "{words}");
    }

    // By name, the form reaches the one that runs.
    let mut cfg = cfg;
    saved(fixture.run(switch("twin", false), &cfg), &mut cfg);
    assert_eq!(
        cfg.plugins_off(),
        [global.display().to_string()].into(),
        "the global twin was switched, the shadowed one untouched"
    );
}

/// A plugin the loader rejected has nothing to trust or switch.
#[test]
fn a_rejected_plugin_cannot_be_switched_or_trusted() {
    let fixture = Fx::new();
    let broken = fixture.dir(false, "broken");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join("plugin.json"), "{ not json").unwrap();
    let cfg = config();
    let words = refused(fixture.run(switch("broken", false), &cfg));
    assert!(
        words.contains("rejected") && words.contains("nothing to switch"),
        "{words}"
    );
    let words = refused(fixture.run(trust("broken", true), &cfg));
    assert!(
        words.contains("rejected") && words.contains("cannot be trusted"),
        "{words}"
    );
    assert_eq!(fixture.state(&cfg, "broken"), PluginState::Unsupported);
    // Its folder can still be removed: it is a plugin folder in a plugin root.
    assert!(matches!(
        fixture.run(remove("broken"), &cfg),
        PluginFormNext::Ask(_)
    ));
}

#[test]
fn trust_and_untrust_pin_and_unpin_a_project_plugin_and_its_skills_follow() {
    let fixture = Fx::new();
    let dir = fixture.skill_plugin(true, "proj");
    let mut cfg = config();
    assert_eq!(fixture.state(&cfg, "proj"), PluginState::Untrusted);

    let trusted = fixture.trusted("proj", &mut cfg);
    assert_eq!(
        trusted.changes,
        [Change::Pin {
            key: format!("{}:proj", fixture.workspace.path().display()),
            hash: content_hash(&dir).unwrap(),
        }]
    );
    assert!(
        trusted.words.starts_with("Trusted plugin proj"),
        "{}",
        trusted.words
    );
    assert!(
        trusted
            .words
            .contains("Reloaded skills: 1 added, 0 removed."),
        "{}",
        trusted.words
    );
    assert_eq!(fixture.state(&cfg, "proj"), PluginState::On);

    let untrusted = saved(fixture.run(trust("proj", false), &cfg), &mut cfg);
    assert!(
        untrusted.words.contains("asks before it loads again"),
        "{}",
        untrusted.words
    );
    assert!(
        untrusted
            .words
            .contains("Reloaded skills: 0 added, 1 removed."),
        "{}",
        untrusted.words
    );
    assert_eq!(fixture.state(&cfg, "proj"), PluginState::Untrusted);
    assert!(cfg.plugins_trusted_pins().is_empty());
}

#[test]
fn switching_writes_the_off_list_and_the_skills_words_follow() {
    let fixture = Fx::new();
    let dir = fixture.skill_plugin(false, "notes");
    let mut cfg = config();
    let key = dir.display().to_string();

    let off = saved(fixture.run(switch("notes", false), &cfg), &mut cfg);
    assert_eq!(off.changes, [Change::Off { key: key.clone() }]);
    assert!(
        off.words.starts_with("Plugin notes is off"),
        "{}",
        off.words
    );
    assert!(
        off.words.contains("Reloaded skills: 0 added, 1 removed."),
        "{}",
        off.words
    );
    assert_eq!(cfg.plugins_off(), [key.clone()].into());
    assert_eq!(fixture.state(&cfg, "notes"), PluginState::Off);

    let on = saved(fixture.run(switch("notes", true), &cfg), &mut cfg);
    assert_eq!(on.changes, [Change::On { key }]);
    assert!(on.words.starts_with("Plugin notes is on."), "{}", on.words);
    assert!(
        on.words.contains("Reloaded skills: 1 added, 0 removed."),
        "{}",
        on.words
    );
    assert!(cfg.plugins_off().is_empty());
}

/// A client that counts no skills (no skills capability is built) gets the
/// same change, and words that leave the skills out.
#[test]
fn without_a_skills_count_the_words_leave_the_skills_out() {
    let fixture = Fx::new();
    let dir = fixture.skill_plugin(false, "notes");
    let cfg = config();
    let place = Place {
        skill_names: None,
        ..fixture.place(&cfg)
    };
    let PluginFormNext::Save(off) = ops::run(switch("notes", false), &place) else {
        panic!("a switch saves");
    };
    assert_eq!(
        off.changes,
        [Change::Off {
            key: dir.display().to_string()
        }]
    );
    assert_eq!(
        off.words,
        "Plugin notes is off: its hooks, skills and servers stop; its folder and data stay."
    );
}

#[test]
fn switching_an_untrusted_project_plugin_on_says_it_still_asks() {
    let fixture = Fx::new();
    fixture.skill_plugin(true, "proj");
    let mut cfg = config();
    saved(fixture.run(switch("proj", false), &cfg), &mut cfg);
    let on = saved(fixture.run(switch("proj", true), &cfg), &mut cfg);
    assert!(
        on.words.contains("untrusted") && on.words.contains("/plugins trust proj"),
        "{}",
        on.words
    );
    assert!(
        on.words.contains("Reloaded skills: 0 added, 0 removed."),
        "an untrusted plugin adds no skill: {}",
        on.words
    );
}

#[test]
fn reload_says_what_it_found() {
    let fixture = Fx::new();
    fixture.skill_plugin(false, "notes");
    fixture.skill_plugin(true, "proj");
    let cfg = config();
    let PluginFormNext::Save(saved) = fixture.run(Command::Reload, &cfg) else {
        panic!("a reload saves");
    };
    assert!(saved.changes.is_empty(), "a reload writes nothing");
    assert_eq!(saved.words, "Reloaded plugins: 2 found, 1 on.");
}

/// A removal asks first, removes the folder and only the folder (its data
/// stays), clears its config, and the skills words say what went.
#[test]
fn remove_asks_first_deletes_the_folder_and_keeps_the_data() {
    let fixture = Fx::new();
    let dir = fixture.skill_plugin(true, "proj");
    let mut cfg = config();
    fixture.trusted("proj", &mut cfg);
    saved(fixture.run(switch("proj", false), &cfg), &mut cfg);
    saved(fixture.run(switch("proj", true), &cfg), &mut cfg);
    std::fs::create_dir_all(fixture.data("proj")).unwrap();
    std::fs::write(fixture.data("proj").join("state"), "kept").unwrap();

    let PluginFormNext::Ask(removal) = fixture.run(remove("proj"), &cfg) else {
        panic!("a removal asks first");
    };
    assert_eq!(removal.question, ops::remove_question("proj"));
    assert_eq!(removal.detail, ".lulu/plugins");
    assert!(
        dir.join("plugin.json").exists(),
        "nothing goes before the yes"
    );

    let gone = saved(removal.confirm(&fixture.place(&cfg)), &mut cfg);
    assert!(!dir.exists(), "its folder is gone");
    assert!(
        gone.words.starts_with("Removed plugin proj."),
        "{}",
        gone.words
    );
    assert!(gone.words.contains("Its data stays in"), "{}", gone.words);
    assert!(
        gone.words.contains("Reloaded skills: 0 added, 1 removed."),
        "{}",
        gone.words
    );
    assert_eq!(
        std::fs::read_to_string(fixture.data("proj").join("state")).unwrap(),
        "kept",
        "PLUGIN_DATA is kept"
    );
    assert!(cfg.plugins_off().is_empty() && cfg.plugins_trusted_pins().is_empty());
    assert_eq!(
        refused(fixture.run(remove("proj"), &cfg)),
        ops::unknown("proj")
    );
}

/// An update cut short between its two renames leaves only the old copy, moved
/// aside: a removal finds the plugin all the same, and leaves no copy that
/// would put it back.
#[test]
fn a_plugin_an_update_left_aside_is_removed_by_its_name() {
    let fixture = Fx::new();
    for project in [false, true] {
        let dir = fixture.skill_plugin(project, "cut");
        let aside = dir.with_file_name(".old-cut_1-9-0");
        std::fs::rename(&dir, &aside).unwrap();
        let mut cfg = config();
        assert!(fixture.found(&cfg).iter().all(|found| found.name != "cut"));

        let PluginFormNext::Ask(removal) = fixture.run(remove("cut"), &cfg) else {
            panic!("the plugin is found and a removal asks first");
        };
        saved(removal.confirm(&fixture.place(&cfg)), &mut cfg);
        assert!(!dir.exists() && !aside.exists());
        assert_eq!(
            refused(fixture.run(remove("cut"), &cfg)),
            ops::unknown("cut")
        );
    }
}

/// The old copies go before the folder: where one cannot go now, because an
/// install runs, the plugin stays too, and no copy brings it back later.
#[test]
fn a_removal_that_cannot_forget_the_old_copies_removes_nothing() {
    let fixture = Fx::new();
    let dir = fixture.skill_plugin(false, "kept");
    let aside = dir.with_file_name(".old-kept_1-9-0");
    let cfg = config();
    let PluginFormNext::Ask(removal) = fixture.run(remove("kept"), &cfg) else {
        panic!("a removal asks first");
    };
    std::fs::create_dir(&aside).unwrap();
    let installs = lulu_home().join("plugin-installs");
    std::fs::create_dir_all(&installs).unwrap();
    let held = root_lock(&installs, dir.parent().unwrap());

    let words = refused(removal.confirm(&fixture.place(&cfg)));
    assert!(
        words.starts_with("Not removed: another install is running in "),
        "{words}"
    );
    assert!(dir.join("plugin.json").is_file() && aside.is_dir());

    drop(held);
    let mut cfg = cfg;
    saved(removal.confirm(&fixture.place(&cfg)), &mut cfg);
    assert!(!dir.exists() && !aside.exists());
}

/// The lock an install holds while it changes the plugin root `root`: named
/// in `installs` by the root's hash.
fn root_lock(installs: &Path, root: &Path) -> std::fs::File {
    let root = dunce::canonicalize(root).unwrap();
    let digest = Sha256::digest(root.as_os_str().as_encoded_bytes());
    let mut name = String::new();
    for byte in digest {
        write!(name, "{byte:02x}").unwrap();
    }
    let file = secure_storage::open_private_lock(&installs.join(format!("{name}.lock"))).unwrap();
    file.try_lock().unwrap();
    file
}

/// A yes removes the plugin the question named, by its folder: a removal for
/// a folder that is not listed, or not a plugin folder of a plugin root, removes
/// nothing.
#[test]
fn remove_never_touches_a_folder_outside_a_plugin_root() {
    let fixture = Fx::new();
    fixture.skill_plugin(false, "real");
    let cfg = config();
    let outside = TempDir::new().unwrap();
    let victim = outside.path().join("real");
    std::fs::create_dir_all(&victim).unwrap();
    std::fs::write(victim.join("precious"), "x").unwrap();

    // A removal built by hand for a folder the list does not hold.
    let forged = Removal {
        name: "real".to_owned(),
        dir: victim.clone(),
        question: String::new(),
        detail: String::new(),
    };
    let words = refused(forged.confirm(&fixture.place(&cfg)));
    assert!(words.contains("nothing was removed"), "{words}");
    assert!(victim.join("precious").exists());

    // `of` refuses a folder outside every plugin root, the data folder, and
    // a plugin folder that is a link.
    let roots = capability_plugins::Roots::lulu(&fixture.dirs);
    let stray = Found {
        name: "real".to_owned(),
        dir: victim.clone(),
        scope: Scope::Global,
        discovered: Discovered::Shadowed,
    };
    let words = Removal::of(&stray, &roots).unwrap_err().to_string();
    assert!(words.contains("not a folder lulu can remove"), "{words}");
    let data = Found {
        name: "data".to_owned(),
        dir: lulu_home().join("plugins/data"),
        scope: Scope::Global,
        discovered: Discovered::Shadowed,
    };
    assert!(Removal::of(&data, &roots).is_err());
    let link = lulu_home().join("plugins/linked");
    capabilities_core::link_folder(&victim, &link);
    let linked = Found {
        name: "linked".to_owned(),
        dir: link,
        scope: Scope::Global,
        discovered: Discovered::Shadowed,
    };
    assert!(Removal::of(&linked, &roots).is_err());
    assert!(victim.join("precious").exists());
}

/// Windows deletes no folder something still holds, such as an `async` hook
/// that runs in it: nothing is removed then, and a later yes finds the plugin.
#[cfg(windows)]
#[test]
fn a_held_plugin_folder_is_left_whole() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let fixture = Fx::new();
    let dir = fixture.skill_plugin(false, "held");
    // Sorts after the manifest, and is shared for reading and writing but not
    // for deletion.
    std::fs::write(dir.join("zz-held"), "x").unwrap();
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(3)
        .open(dir.join("zz-held"))
        .unwrap();
    let mut cfg = config();
    let PluginFormNext::Ask(removal) = fixture.run(remove("held"), &cfg) else {
        panic!("a removal asks first");
    };
    let words = refused(removal.confirm(&fixture.place(&cfg)));
    assert!(words.starts_with("Not removed: "), "{words}");
    assert!(dir.join("plugin.json").exists());
    drop(held);
    let step = removal.confirm(&fixture.place(&cfg));
    saved(step, &mut cfg);
    assert!(!dir.exists());
}
