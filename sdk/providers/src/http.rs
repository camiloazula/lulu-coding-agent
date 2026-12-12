//! Shared provider HTTP facade.
//!
//! Concrete responsibilities live in focused private modules while callers
//! retain one provider-neutral import surface.

mod capture;
mod client;
mod error;
mod retry;
mod skipped;
mod sse;
mod stream;

#[cfg(test)]
mod test_server;
#[cfg(test)]
mod tests;

pub use capture::{raw_stream_capture_on, set_raw_stream_sink, RawStreamSink};
pub(crate) use client::build_client;
#[cfg(test)]
pub(crate) use client::{build_client_with_idle, STREAM_IDLE_TIMEOUT};
pub(crate) use error::{
    classify_http_error, classify_sse_error_event, request_error, REDIRECT_REFUSED,
};
#[cfg(test)]
pub(crate) use error::{
    is_context_overflow, is_out_of_memory, is_permanent_request_error, is_transient_overload,
    MAX_RETRY_AFTER_SECS,
};
#[cfg(test)]
use retry::retry_wait;
pub(crate) use retry::{ensure_success, send_with_retry};
pub(crate) use skipped::{record_raw_stop, warn_unrecognised_stop, Skipped};
pub(crate) use sse::sse_data;
#[cfg(test)]
pub(crate) use sse::{sse_data_capped, sse_data_with_idle, SSE_MAX_LINE_BYTES};
pub(crate) use stream::{complete_from_stream, u64_to_u32, StreamAccumulator};
#[cfg(test)]
pub(crate) use test_server::{
    serve_accept_then_stall, serve_recording, serve_scripted, serve_sse_after_silence,
    serve_sse_once, serve_sse_once_capturing_request, serve_status_counting, unbound_addr,
    RecordedRequest,
};
