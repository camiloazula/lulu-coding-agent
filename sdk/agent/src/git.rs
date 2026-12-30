//! The `git` lulu starts for itself, built in one place.

use std::path::Path;
use std::process::Command;

use capabilities_core::program_path::no_window;

/// `git args` to run in `dir` for lulu's own use, outside the sandbox. It runs
/// no hook of the hooks folder (`core.hooksPath` may name tracked files, which
/// a command in the sandbox can edit) and no `core.fsmonitor` program. What
/// else a git config names still runs: clean and smudge filters, which git-lfs
/// needs, `core.sshCommand`, and a hook the config itself defines. So git is
/// not handed the provider and search keys of [`config::SECRET_ENV_VARS`].
pub(crate) fn command(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(dir)
        // A read that refreshes the index (`git status`) does not take the
        // repository's lock, so it never makes the person's own git wait.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(["-c", "core.fsmonitor=false"])
        .args(args);
    for variable in config::SECRET_ENV_VARS {
        command.env_remove(variable);
    }
    no_window(&mut command);
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_is_not_handed_the_keys_lulu_reads() {
        let command = command(Path::new("."), &["status"]);
        for variable in config::SECRET_ENV_VARS {
            assert!(
                command
                    .get_envs()
                    .any(|(name, value)| name == *variable && value.is_none()),
                "{variable}"
            );
        }
    }
}
