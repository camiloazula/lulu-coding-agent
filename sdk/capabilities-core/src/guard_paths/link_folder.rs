//! The link to a folder that the tests of the crates above make.
#![expect(clippy::unwrap_used, reason = "a test's set-up fails the test loudly")]

use std::path::Path;

/// A link to the folder `target` at `link`: a symlink on Unix, a junction on
/// Windows, which needs no privilege there.
pub fn link_folder(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        // `mklink` reads a `/` as the start of a switch.
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([link, target].map(crate::native_separators))
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
}
