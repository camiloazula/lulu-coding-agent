//! A question a command asks the editor before it acts: a permission request
//! with two buttons, its yes and its no.

use super::super::{
    Content, ContentBlock, PermissionOption, PermissionOptionKind, RequestPermissionOutcome,
    RequestPermissionRequest, Result, SessionUpdate, TextContent, ToolCallContent, ToolCallStatus,
    ToolCallUpdate, ToolCallUpdateFields, ToolKind,
};
use super::Answering;

/// One button: the option's id and its label.
#[derive(Debug, Clone, Copy)]
pub(super) struct Button {
    pub(super) id: &'static str,
    pub(super) label: &'static str,
}

/// What the editor is asked.
pub(super) struct EditorQuestion {
    /// The question, the call's title.
    pub(super) title: String,
    pub(super) kind: ToolKind,
    /// What the question is about, as its content, when there is something.
    pub(super) detail: Option<String>,
    /// The prefix of the call's id.
    pub(super) call: &'static str,
    pub(super) yes: Button,
    pub(super) no: Button,
}

/// Ask the editor `question`. Only its yes goes ahead; its no, a cancel or
/// any other answer does not.
pub(super) async fn ask_editor(
    answering: &Answering<'_>,
    question: EditorQuestion,
) -> Result<bool> {
    let (state, cx, session_id) = (answering.state, answering.cx, answering.session_id);
    let EditorQuestion {
        title,
        kind,
        detail,
        call,
        yes,
        no,
    } = question;
    let call_id = state.next_tool_call_id(call);
    let mut fields = ToolCallUpdateFields::new()
        .title(title)
        .kind(kind)
        .status(ToolCallStatus::Pending);
    if let Some(detail) = detail {
        fields = fields.content(vec![ToolCallContent::Content(Content::new(
            ContentBlock::Text(TextContent::new(detail)),
        ))]);
    }
    let asked = ToolCallUpdate::new(call_id.clone(), fields);
    let options = vec![
        PermissionOption::new(
            yes.id,
            yes.label.to_string(),
            PermissionOptionKind::AllowOnce,
        ),
        PermissionOption::new(
            no.id,
            no.label.to_string(),
            PermissionOptionKind::RejectOnce,
        ),
    ];
    let answer = cx
        .send_request(RequestPermissionRequest::new(
            session_id.clone(),
            asked,
            options,
        ))
        .block_task()
        .await;
    let answer = match answer {
        Ok(answer) => answer,
        Err(error) => {
            // The editor failed the question: its entry must not stay
            // pending either. Best effort; the error is what is returned.
            let _ = state.chunk(
                cx,
                session_id,
                SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                    call_id,
                    ToolCallUpdateFields::new().status(ToolCallStatus::Failed),
                )),
            );
            return Err(error);
        }
    };
    let agreed = matches!(
        answer.outcome,
        RequestPermissionOutcome::Selected(choice) if choice.option_id.0.as_ref() == yes.id
    );
    // Settle the question's call, so the editor's entry does not stay
    // pending: done on a yes, failed on a no or a cancel, as a denied call
    // is.
    let status = if agreed {
        ToolCallStatus::Completed
    } else {
        ToolCallStatus::Failed
    };
    state.chunk(
        cx,
        session_id,
        SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            call_id,
            ToolCallUpdateFields::new().status(status),
        )),
    )?;
    Ok(agreed)
}
