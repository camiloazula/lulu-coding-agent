//! Opt-in capture of each response's raw stream (`logger.capture_raw_streams`).
//!
//! The providers own the bytes but not the storage: the binary installs a sink
//! (the telemetry crate's private, retention-pruned file under `~/.lulu/logs`)
//! and every streamed response hands it the exact bytes the server sent. With
//! no sink installed, the default, nothing is buffered or written.

use std::sync::{Arc, PoisonError, RwLock};

/// Receives one response's raw stream: a label (provider and URL) and the
/// bytes exactly as they arrived.
pub type RawStreamSink = Arc<dyn Fn(&str, &[u8]) + Send + Sync>;

static RAW_STREAM_SINK: RwLock<Option<RawStreamSink>> = RwLock::new(None);

/// Install or remove the raw stream sink. `None` (the default) turns capture
/// off; responses already streaming keep the sink they started with.
pub fn set_raw_stream_sink(sink: Option<RawStreamSink>) {
    *RAW_STREAM_SINK
        .write()
        .unwrap_or_else(PoisonError::into_inner) = sink;
}

/// Whether a raw stream sink is installed: each response's raw stream is
/// being captured.
#[must_use]
pub fn raw_stream_capture_on() -> bool {
    current_sink().is_some()
}

fn current_sink() -> Option<RawStreamSink> {
    RAW_STREAM_SINK
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// The raw bytes of one response, handed to the sink when it is dropped, so a
/// stream that fails, is cancelled or ends early is still captured.
pub(crate) struct RawCapture {
    sink: RawStreamSink,
    label: String,
    bytes: Vec<u8>,
}

impl RawCapture {
    /// Start capturing a response when a sink is installed.
    pub(crate) fn start(provider: &str, url: &str) -> Option<Self> {
        current_sink().map(|sink| Self {
            sink,
            label: format!("{provider} {url}"),
            bytes: Vec::new(),
        })
    }

    pub(crate) fn push(&mut self, chunk: &[u8]) {
        self.bytes.extend_from_slice(chunk);
    }
}

impl Drop for RawCapture {
    fn drop(&mut self) {
        (self.sink)(&self.label, &self.bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::{current_sink, raw_stream_capture_on, set_raw_stream_sink, RawStreamSink};
    use futures::StreamExt;
    use std::sync::{Arc, Mutex};

    /// Serialises the tests that install the process-wide sink.
    static SINK_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    #[tokio::test]
    async fn capture_is_off_until_a_sink_is_installed() {
        let _lock = SINK_LOCK.lock().await;
        assert!(current_sink().is_none(), "no sink is installed by default");
        assert!(!raw_stream_capture_on());
        assert!(super::RawCapture::start("openai", "http://x").is_none());
    }

    /// A thread that panicked while it held the sink changes nothing: the
    /// sink is installed, read and removed as before.
    #[tokio::test]
    async fn a_poisoned_sink_lock_is_used_as_before() {
        let _lock = SINK_LOCK.lock().await;
        std::thread::scope(|scope| {
            let holder = scope.spawn(|| {
                let _held = super::RAW_STREAM_SINK.write();
                std::panic::resume_unwind(Box::new("the holder fails"));
            });
            assert!(holder.join().is_err(), "the holder panicked");
        });
        assert!(super::RAW_STREAM_SINK.is_poisoned());
        set_raw_stream_sink(Some(Arc::new(|_, _| {})));
        assert!(raw_stream_capture_on());
        set_raw_stream_sink(None);
        assert!(!raw_stream_capture_on());
    }

    /// One captured response: its label and its bytes.
    type Record = (String, Vec<u8>);

    #[tokio::test]
    async fn a_streamed_response_reaches_the_sink_byte_for_byte() {
        let _lock = SINK_LOCK.lock().await;
        let body = "event: ping\ndata: {\"a\":1}\n\ndata:{\"b\":2}\n\n";
        let base_url = crate::http::serve_sse_once(body).await;
        let seen: Arc<Mutex<Vec<Record>>> = Arc::default();
        let recorder = seen.clone();
        let sink: RawStreamSink = Arc::new(move |label, bytes| {
            recorder
                .lock()
                .unwrap()
                .push((label.to_string(), bytes.to_vec()));
        });
        set_raw_stream_sink(Some(sink));
        assert!(raw_stream_capture_on());

        let response = reqwest::get(format!("{base_url}/stream")).await.unwrap();
        let payloads: Vec<String> = crate::http::sse_data(response, "openai")
            .map(Result::unwrap)
            .collect()
            .await;
        set_raw_stream_sink(None);
        assert!(!raw_stream_capture_on());

        assert_eq!(payloads, ["{\"a\":1}", "{\"b\":2}"]);
        let seen = seen.lock().unwrap();
        let ours: Vec<_> = seen
            .iter()
            .filter(|(label, _)| label.contains(&base_url))
            .collect();
        assert_eq!(ours.len(), 1, "one record per response: {seen:?}");
        assert!(ours[0].0.starts_with("openai "), "{}", ours[0].0);
        assert_eq!(ours[0].1, body.as_bytes());
    }
}
