#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use crate::loader::merge::append_instructions;
use crate::schema::ProviderConfig;
use model::ProviderName;
use secrecy::ExposeSecret;

mod overlay;
mod parsing;
mod project;
mod providers;

/// A unique temp path per call so parallel tests don't collide. The
/// config crate has no `tempfile` dep, so this hand-rolls one.
fn unique_tmp_path() -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static CTR: AtomicU64 = AtomicU64::new(0);
    let n = CTR.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("lulu-cfg-{pid}-{nanos}-{n}.yaml"))
}

fn named(name: &str) -> ProviderName {
    ProviderName::new(name).unwrap()
}

const FIVE_PROVIDERS: &str = "\
providers:
  Local Ollama:
    protocol: openai-compatible
    base_url: http://localhost:11434/v1
  Work OpenAI:
    protocol: openai-compatible
    base_url: https://work.example/v1
  Groq:
    protocol: openai-compatible
    base_url: https://api.groq.com/openai/v1
  LM Studio:
    protocol: openai-compatible
    base_url: http://localhost:1234/v1
  Claude Proxy:
    protocol: anthropic-compatible
    base_url: https://claude.example/v1
";
