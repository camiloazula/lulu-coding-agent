//! The Lulu home override, in a test binary of its own: it is set once per
//! process, so no other config test shares this process's cell.

use config::StorageDirs;
use std::path::Path;

#[test]
fn the_override_replaces_the_default_and_is_set_once() {
    let default_root = StorageDirs::lulu_home();
    assert!(default_root.root().ends_with(".lulu"));
    assert_eq!(StorageDirs::default_lulu_home(), default_root);

    StorageDirs::set_lulu_home_override("/tmp/lulu-sandbox").expect("the first choice stands");
    let home = StorageDirs::lulu_home();
    assert_eq!(home.root(), Path::new("/tmp/lulu-sandbox"));
    assert_eq!(
        home.config_file(),
        Path::new("/tmp/lulu-sandbox/config.yaml")
    );
    assert_eq!(home.sessions(), Path::new("/tmp/lulu-sandbox/sessions"));
    assert_eq!(home.logs(), Path::new("/tmp/lulu-sandbox/logs"));
    assert_eq!(
        StorageDirs::default_lulu_home(),
        default_root,
        "the default is still `~/.lulu`"
    );

    let second = StorageDirs::set_lulu_home_override("/tmp/other").unwrap_err();
    assert_eq!(second.root, Path::new("/tmp/lulu-sandbox"));
    assert_eq!(
        StorageDirs::lulu_home().root(),
        Path::new("/tmp/lulu-sandbox")
    );
}
