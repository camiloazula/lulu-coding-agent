//! The runs of a session: the ones waiting on a choice, and the ones saved
//! for the next message ([`Runs`]).

use std::path::PathBuf;
use std::time::Duration;

use model::Part;
use tokio::sync::oneshot;

use super::{run_until, skipped, Ended, Epoch, ShellRun};
use crate::turn::Block;

/// What a frontend does about the runs after a change: the blocks to put in
/// the conversation now.
pub type Print = Vec<Block>;

/// The runs waiting on a choice and the ones saved for the next message.
#[derive(Debug, Default)]
pub struct Runs {
    /// Finished, no choice made yet: the card shows them.
    asking: Vec<ShellRun>,
    /// Saved, in the order they ran, to go with the next message.
    saved: Vec<ShellRun>,
    /// Stopped while a turn ran, so not printed yet; they ask nothing and
    /// are never sent.
    stopped: Vec<Block>,
    /// One for each run going: firing it stops the run.
    going: Vec<oneshot::Sender<()>>,
    /// The runs started whose end was not handed to [`Runs::ended`] yet. A run
    /// counts until then, not until it is done: between the two a press of
    /// `esc` is still the run's, and never the turn's.
    pending: usize,
    /// The conversation the runs belong to.
    epoch: Epoch,
    /// The runs ended so far: each run's step gets an id of its own from
    /// it ([`local_call_id`]), so one is never taken for another.
    ran: u64,
    /// The last run that ended, as its step: what a frontend tells the
    /// trace ([`crate::turn::Transcript::ran_locally`]).
    last: Option<Block>,
}

/// The id of the step of the `n`th `!cmd` run to end in a conversation: no
/// other step shares it (a model's call is never named so).
#[must_use]
pub fn local_call_id(n: u64) -> String {
    format!("local-command-{n}")
}

/// The id of the step of the `n`th `!cmd` run read back from a saved
/// transcript ([`SavedRun::n`](super::SavedRun::n)): no other step shares it, a live run's
/// ([`local_call_id`]) included.
#[must_use]
pub fn saved_call_id(n: u64) -> String {
    format!("local-command-saved-{n}")
}

/// The saved runs taken for a message being sent.
#[derive(Debug)]
pub struct TakenRuns {
    /// Runs not in the conversation yet that go above the message.
    pub print: Print,
    /// One text part per saved run, in the order they ran.
    pub parts: Vec<Part>,
}

impl Runs {
    /// Begin running `command` in `folder` (see [`run`](super::run)). The caller drives
    /// the returned run on its runtime and hands what it ends as to
    /// [`Self::ended`]; it ends as `None` (nothing to hand over) when the
    /// conversation was left ([`Self::clear`]) first. Dropping the run kills
    /// the command, so a runtime that goes takes its commands with it.
    pub fn start(
        &mut self,
        command: String,
        folder: PathBuf,
        timeout: Duration,
    ) -> impl std::future::Future<Output = Option<Ended>> + Send + 'static {
        let (stop, stopped) = oneshot::channel();
        self.going.retain(|going| !going.is_closed());
        self.going.push(stop);
        self.pending += 1;
        run_until(command, folder, timeout, stopped, self.epoch)
    }

    /// Whether a run is going: started, and its end not handed to
    /// [`Self::ended`] yet.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.pending > 0
    }

    /// Stop every run going; each ends as [`Ended::Stopped`], unless it had
    /// ended already, and then the press is used up and its end is handed in
    /// as it was. Whether there was a run to take the press.
    pub fn stop(&mut self) -> bool {
        for going in self.going.drain(..) {
            let _ = going.send(());
        }
        self.is_running()
    }

    /// A run ended as `ended`: a finished one asks ([`Self::finished`]); a
    /// stopped one is printed between turns and held to be printed after the
    /// turn's rows during one, and asks nothing.
    /// An end from a conversation left since the run started is ignored: it
    /// is not counted, printed or asked about.
    pub fn ended(&mut self, ended: Ended, turn_running: bool) -> Print {
        let (Ended::Finished(_, epoch) | Ended::Stopped(_, epoch)) = &ended;
        if *epoch != self.epoch {
            return Vec::new();
        }
        self.pending = self.pending.saturating_sub(1);
        match ended {
            Ended::Finished(block, _) => self.finished(block, turn_running),
            Ended::Stopped(block, _) => {
                let block = self.stamp(block);
                if turn_running {
                    self.stopped.push(block);
                    Vec::new()
                } else {
                    vec![block]
                }
            }
        }
    }

    /// `block`, the step a run ended as, with an id of its own; it is the
    /// last run ended.
    fn stamp(&mut self, mut block: Block) -> Block {
        self.ran += 1;
        if let Block::ToolCall { call_id, .. } = &mut block {
            *call_id = local_call_id(self.ran);
        }
        self.last = Some(block.clone());
        block
    }

    /// The step the last run ended as, once: what a frontend that draws a
    /// trace hands it ([`crate::turn::Transcript::ran_locally`]).
    pub fn take_last(&mut self) -> Option<Block> {
        self.last.take()
    }

    /// Whether the card is up.
    #[must_use]
    pub fn is_asking(&self) -> bool {
        !self.asking.is_empty()
    }

    /// The runs asking, in the order they ran.
    #[must_use]
    pub fn asking(&self) -> &[ShellRun] {
        &self.asking
    }

    /// The runs saved for the next message.
    #[must_use]
    pub fn saved(&self) -> &[ShellRun] {
        &self.saved
    }

    /// The latest run asking whose row is not in the conversation yet: the
    /// one whose output the card shows.
    #[must_use]
    pub fn unprinted(&self) -> Option<&ShellRun> {
        self.asking.iter().rev().find(|run| !run.printed)
    }

    /// A run ended with `block`. Between turns its row is printed at once
    /// (the block comes back); during a turn it waits in the card. Either way
    /// it asks.
    pub fn finished(&mut self, block: Block, turn_running: bool) -> Print {
        let block = self.stamp(block);
        let print = if turn_running {
            Vec::new()
        } else {
            vec![block.clone()]
        };
        self.asking.push(ShellRun {
            block,
            during_turn: turn_running,
            printed: !turn_running,
        });
        print
    }

    /// Save: every run asking is saved. One that waited out a turn is
    /// printed now if the turn is over, else when it ends
    /// ([`Self::print_saved`]).
    pub fn save(&mut self, turn_running: bool) -> Print {
        let asking = std::mem::take(&mut self.asking);
        self.saved.extend(asking);
        if turn_running {
            Vec::new()
        } else {
            self.print_saved()
        }
    }

    /// Skip: every run asking stays out of the conversation. A printed one
    /// gets a notice saying so (the words come back); one that waited out a
    /// turn leaves nothing behind.
    pub fn skip(&mut self) -> Vec<String> {
        std::mem::take(&mut self.asking)
            .into_iter()
            .filter(|run| run.printed)
            .map(|run| skipped(run.command()))
            .collect()
    }

    /// The saved runs that waited out a turn, now to be printed: called when
    /// the turn ends, after its own rows.
    pub fn print_saved(&mut self) -> Print {
        let mut print: Print = self
            .saved
            .iter_mut()
            .filter(|run| !run.printed)
            .map(|run| {
                run.printed = true;
                run.block.clone()
            })
            .collect();
        print.append(&mut self.stopped);
        print
    }

    /// The saved runs as parts for the message being sent (a card still up
    /// counts as saved: sending is saving), in the order they ran, each cut
    /// to `budget` characters. Empties the saved list.
    pub fn take_parts(&mut self, turn_running: bool, budget: usize) -> TakenRuns {
        let print = self.save(turn_running);
        let parts = std::mem::take(&mut self.saved)
            .iter()
            .map(|run| Part::Text {
                content: run.for_model(budget).into(),
            })
            .collect();
        TakenRuns { print, parts }
    }

    /// A conversation left: the runs asking or saved go with it, and a run
    /// going is dropped, which kills it.
    pub fn clear(&mut self) {
        self.last = None;
        self.asking.clear();
        self.saved.clear();
        self.stopped.clear();
        self.going.clear();
        self.pending = 0;
        self.epoch = Epoch(self.epoch.0 + 1);
    }
}
