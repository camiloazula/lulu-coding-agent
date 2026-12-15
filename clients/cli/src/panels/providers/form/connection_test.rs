//! `Test connection` (§9.12) on the form: the row that shows the test and the
//! key that starts it. The test itself — what it asks, with which key and for
//! which address, and the words of its answer — is
//! [`agent::provider_ops::connection_test`], the same for every frontend.

use agent::config::Config;
use agent::provider_ops::connection_test::{ConnectionTestStanding, ASKING, TESTING};

use super::{ProviderForm, TEST_CONNECTION};
use crate::panels::sheet::Row;
use crate::panels::PanelAction;

impl ProviderForm {
    /// Show the test on its row: `testing…` while it runs, the answer on the
    /// detail line after.
    pub(super) fn show_test(&self, rows: &mut [Row]) {
        let Some(row) = rows.iter_mut().find(|row| row.id == TEST_CONNECTION) else {
            return;
        };
        match self.model.test.standing() {
            ConnectionTestStanding::Idle => {}
            ConnectionTestStanding::Asking => {
                row.aside = TESTING.to_string();
                row.detail = ASKING.to_string();
            }
            ConnectionTestStanding::Answered(outcome) => {
                row.failed = !outcome.reachable;
                row.detail = outcome.words;
            }
        }
    }

    /// `enter` on `Test connection`: start a test, unless one runs. A form
    /// that cannot say yet where to ask says what is missing.
    pub(super) fn run_test(&mut self, cfg: &Config) -> PanelAction {
        self.model.run_test(cfg).into()
    }
}

#[cfg(test)]
impl ProviderForm {
    /// The form with its test standing as a golden screen draws it: waiting
    /// (`None`), or answered with `words`, `reachable` or not.
    pub(crate) fn with_test_standing_at(mut self, answer: Option<(&str, bool)>) -> Self {
        self.model.test = agent::provider_ops::connection_test::Test::standing_at(answer.map(
            |(words, reachable)| agent::provider_ops::connection_test::TestVerdict {
                words: words.to_string(),
                reachable,
                problem: (!reachable).then(|| agent::provider_ops::ProviderProblem::plain(words)),
            },
        ));
        self
    }
}

#[cfg(test)]
mod tests;
