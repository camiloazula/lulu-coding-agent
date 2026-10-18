use super::*;

#[test]
fn normalize_window_canonicalizes_or_clears() {
    assert_eq!(normalize_window("1280x800"), "1280x800");
    assert_eq!(normalize_window(" 1024 X 768 "), "1024x768");
    assert_eq!(normalize_window("default"), "");
    assert_eq!(normalize_window(""), "");
    assert_eq!(normalize_window("junk"), "");
}

#[test]
fn the_labels_follow_whether_chrome_runs() {
    assert_eq!(restart_label(true), "Restart browser");
    assert_eq!(restart_label(false), "Start browser");
    assert_eq!(
        note(true),
        "Chrome is running; a change applies after a restart."
    );
    assert_eq!(
        note(false),
        "Chrome is not running; a change applies when it starts."
    );
}

#[test]
fn a_setting_is_stored_and_read_back() {
    let writer = ConfigWriter::test_sink();
    let mut cfg = Arc::new(Config::default());
    let mut global = Arc::clone(&cfg);
    assert!(headless(&cfg));
    assert_eq!(stored(&cfg, WINDOW.id), None);

    toggle_headless(&mut cfg, &mut global, &writer, |_| {});
    assert!(!headless(&cfg));
    assert!(!headless(&global));
    toggle_headless(&mut cfg, &mut global, &writer, |_| {});
    assert!(headless(&cfg));

    set_window(" 1024 X 768 ", &mut cfg, &mut global, &writer, |_| {});
    assert_eq!(stored(&cfg, WINDOW.id).as_deref(), Some("1024x768"));
    set_window("junk", &mut cfg, &mut global, &writer, |_| {});
    assert_eq!(stored(&cfg, WINDOW.id), None);

    set_chrome(" /usr/bin/chrome ", &mut cfg, &mut global, &writer, |_| {});
    assert_eq!(
        stored(&global, CHROME.id).as_deref(),
        Some("/usr/bin/chrome")
    );
}

/// The capability is told the saved config, once it is saved.
#[test]
fn the_client_is_handed_the_saved_config() {
    let writer = ConfigWriter::test_sink();
    let mut cfg = Arc::new(Config::default());
    let mut global = Arc::clone(&cfg);
    let mut seen = None;
    set_window("800x600", &mut cfg, &mut global, &writer, |saved| {
        seen = stored(saved, WINDOW.id);
    });
    assert_eq!(seen.as_deref(), Some("800x600"));
}
