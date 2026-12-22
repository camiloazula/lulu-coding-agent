//! What the tests that start a plugin's programs share: putting a test program
//! in a plugin, and asking whether a process is there.

use std::path::Path;

/// Put the test program `built` at `path`, as `.exe` on Windows, where lulu
/// finds `./bin/server` by that file.
pub(crate) fn place_program(built: &str, path: &Path) {
    // A link, not a copy, on Unix: a file this process wrote can be open for
    // writing in a child forked and not yet exec'd, and running it then fails
    // with "Text file busy".
    #[cfg(unix)]
    std::fs::hard_link(built, path).unwrap();
    // A copy on Windows, which has no fork, and whose build folder may be on
    // another drive than the temporary one, where no hard link reaches.
    #[cfg(windows)]
    std::fs::copy(built, path.with_extension("exe")).unwrap();
}

/// Whether process `pid` is still there.
pub(crate) fn alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        use nix::errno::Errno;
        use nix::sys::signal::kill;
        use nix::unistd::Pid;
        kill(Pid::from_raw(i32::try_from(pid).unwrap()), None) != Err(Errno::ESRCH)
    }
    #[cfg(windows)]
    {
        let listed = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .unwrap();
        assert!(listed.status.success(), "{listed:?}");
        String::from_utf8_lossy(&listed.stdout).contains(&format!("\"{pid}\""))
    }
}
