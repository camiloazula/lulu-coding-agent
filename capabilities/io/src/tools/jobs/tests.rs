//! The job model end to end through the tools' own runs: a command that
//! outlives its foreground budget, `background`, `wait`, `stop`, and what a
//! cancel, a session's end and a shell's `&` do to what they started.
use std::path::PathBuf;
use std::time::{Duration, Instant};

use capabilities_core::jobs::{JobBoard, JobOrigin};
use capabilities_core::witness::Witness;
use capabilities_core::ToolCode;

use super::*;
use crate::state::Timing;
use crate::tools::bash::{run_bash, BashCaller};

mod carrying_on;
mod left_behind;

/// A session with its own workspace and a short foreground budget.
struct Env {
    dir: tempfile::TempDir,
    inner: Arc<Inner>,
    ctx: CapabilityContext,
}

impl Env {
    /// The soft limit, the background grace and the hard limit, in
    /// milliseconds. A command a test wants to outlive its budget sleeps for
    /// half a minute and is stopped at the end of the test.
    fn new(soft: u64, grace: u64, hard: u64) -> Self {
        let dir = tempfile::tempdir().expect("temp workspace");
        let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
        inner.set_timing(Timing {
            soft: Duration::from_millis(soft),
            grace: Duration::from_millis(grace),
            hard: Duration::from_millis(hard),
        });
        Self {
            dir,
            inner,
            ctx: CapabilityContext::detached(),
        }
    }

    async fn bash(&self, command: &str) -> ToolResponse<BashData> {
        run_bash(
            &self.inner,
            &self.ctx,
            command.to_string(),
            BashCaller::Model { background: false },
        )
        .await
    }

    async fn background(&self, command: &str) -> ToolResponse<BashData> {
        run_bash(
            &self.inner,
            &self.ctx,
            command.to_string(),
            BashCaller::Model { background: true },
        )
        .await
    }

    async fn wait(&self) -> ToolResponse<BashData> {
        run_wait(&self.inner, &self.ctx).await
    }

    async fn stop(&self) -> ToolResponse<BashData> {
        run_stop(&self.inner, &self.ctx).await
    }

    fn board(&self) -> Arc<JobBoard> {
        JobBoard::of(&self.ctx.session.state)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Let the command waiting for `trigger` go on.
    fn go(&self, trigger: &str) {
        std::fs::write(self.path(trigger), "").expect("the trigger file");
    }

    /// Wait for `count` jobs to have ended, ten seconds at most.
    async fn jobs_ended(&self, count: u64) {
        for _ in 0..400 {
            if self.board().ended() >= count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("{count} job(s) never ended");
    }
}

/// A witness, and the script that opens its socket and then runs `command`.
async fn witnessed(command: &str) -> (Witness, String) {
    let witness = Witness::bind().await.expect("a port");
    let script = format!("{}\n{command}", witness.line());
    (witness, script)
}

/// A loop that runs until the file `over` exists, for a process nothing tracks:
/// the test ends it itself. It gives up by itself when a failed test never does.
const UNTIL_OVER: &str = "for ((i = 0; i < 1200; i++)); do [ -f over ] && break; sleep 0.1; done";

/// A command that runs until the file `trigger` exists in the workspace, and
/// then writes `line`: what ends it is a step of the test, and no clock.
fn until(trigger: &str, line: &str) -> String {
    format!("while [ ! -f {trigger} ]; do sleep 0.05; done; echo {line}")
}

fn data(response: &ToolResponse<BashData>) -> &BashData {
    response.data.as_ref().expect("the result has data")
}

/// `wait` until the job ends, the way a model does: a call at a time.
async fn wait_to_the_end(env: &Env) -> ToolResponse<BashData> {
    for _ in 0..100 {
        let response = env.wait().await;
        if data(&response).job.is_none() {
            return response;
        }
    }
    panic!("the job did not end");
}

/// The byte lengths `cut` leaves of `count` `a`s, a character and eight
/// `b`s, for a two-, a three- and a four-byte character and each `count`
/// from `from` to `to`: somewhere in the range the character goes across the
/// cut, and somewhere it ends at it.
fn kept(cut: impl Fn(&str) -> String, from: usize, to: usize) -> String {
    ["é", "€", "😀"]
        .iter()
        .map(|character| {
            let lengths: Vec<String> = (from..=to)
                .map(|count| {
                    let text = format!("{}{character}bbbbbbbb", "a".repeat(count));
                    cut(&text).len().to_string()
                })
                .collect();
            format!("{character} {}", lengths.join(" "))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// `fit` keeps whole characters within the summary's limit.
#[test]
fn a_fitted_summary_is_cut_before_a_character_across_the_cut() {
    assert_eq!(
        kept(
            |text| fit(text.to_string()),
            MAX_SUMMARY_BYTES - 4,
            MAX_SUMMARY_BYTES
        ),
        "é 200 200 200 199 200, € 200 200 198 199 200, 😀 200 197 198 199 200"
    );
}
