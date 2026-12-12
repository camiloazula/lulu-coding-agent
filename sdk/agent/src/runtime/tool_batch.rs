//! A batch of tool calls as it is run: [`ToolBatch`], and the refusal of a call before dispatch.

use model::DeferredCall;

use super::open_run::OpenRun;
use super::tool_dispatch::tool_label;
use super::{Deps, RunEvent};

/// One iteration's dispatched tool calls: the `(call_id, result_body)` pairs
/// the loop appends as the tool-results user message, how many of them were
/// refused by a guard of the run rather than run (they feed the refused-call
/// streak), how many ran (a gate allowed them, whatever they returned), and
/// the calls left unanswered (non-empty means the run must end deferred: the
/// first one a gate deferred, then every later call without a result; none of
/// them ran).
pub(super) struct ToolBatch {
    pub(super) results: Vec<(String, String)>,
    pub(super) refused: usize,
    pub(super) ran: usize,
    pub(super) deferred: Vec<DeferredCall>,
}

impl ToolBatch {
    /// Answer a call that never reached dispatch (malformed args, a
    /// deferred call's denial, or a call a guard of the run refused) with
    /// `refusal`'s result, and count it as refused when the refusal says so.
    /// Mirrors the `ToolStart`/`ToolEnd` event shape dispatch uses, so the
    /// UI still shows the call and its (error) result, then records the
    /// pairing in the batch's results.
    pub(super) async fn refuse<D: Deps>(
        &mut self,
        run: &OpenRun<'_, D>,
        id: &str,
        name: &str,
        args: serde_json::Value,
        refusal: CallRefusal,
    ) {
        let CallRefusal {
            result: err_result,
            held,
            counts,
        } = refusal;
        self.refused += usize::from(counts);
        run.events
            .send(RunEvent::ToolStart {
                name: name.to_string(),
                label: tool_label(run.runner, name, &args),
                args,
                call_id: id.to_string(),
            })
            .await;
        run.events
            .send(RunEvent::ToolEnd {
                call_id: id.to_string(),
                result: err_result.clone(),
                held,
            })
            .await;
        self.results.push((id.to_string(), err_result));
    }
}

/// What a call that never reached dispatch ends with: the result the model
/// reads and, when one of the run's own guards refused the call, which: the
/// frontends show that, not the failure the model reads. `counts` says
/// whether it is a refused call for the batch's count, which feeds the
/// refused-call streak (`settle_batch`).
pub(super) struct CallRefusal {
    pub(super) result: String,
    pub(super) held: Option<crate::Held>,
    pub(super) counts: bool,
}

impl CallRefusal {
    /// A call that failed before it ran (its arguments could not be read, a
    /// deferred call's denial): the model's failure, not a guard's, and not
    /// a refused call.
    pub(super) const fn failure(result: String) -> Self {
        Self {
            result,
            held: None,
            counts: false,
        }
    }

    /// A call a guard of the run held back: a refused call.
    pub(super) const fn held(result: String, held: crate::Held) -> Self {
        Self {
            result,
            held: Some(held),
            counts: true,
        }
    }
}
