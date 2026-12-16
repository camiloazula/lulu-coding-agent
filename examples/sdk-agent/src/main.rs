//! A local agent on `lulu-sdk` alone: Lulu's default capabilities plus one
//! tool of its own. `cargo run -p sdk-agent -- [--model PROVIDER:ID]
//! [--base-url URL] [--protocol openai-compatible|anthropic-compatible]
//! PROMPT...` runs one turn and prints the answer. `PROVIDER` is any name you
//! like; only `anthropic` and `openai` know their protocol without `--protocol`.

use std::sync::Arc;

use lulu_sdk::prelude::*;
use tokio::sync::Mutex;

/// What to add to the tally.
#[derive(serde::Deserialize, ToolArgs)]
struct AddArgs {
    #[field(description = "The amount to add; negative to subtract.")]
    amount: f64,
}

/// The running total after an addition.
#[derive(Clone, serde::Serialize, ToolResult)]
struct Total {
    #[field(description = "The running total after this addition.")]
    total: f64,
}

/// A running total, kept across the model's calls. It changes nothing
/// outside this process, so its tool is `read_only`: it needs no approval.
#[derive(Clone, Default)]
struct Tally(Arc<Mutex<f64>>);

impl Tally {
    #[tool(
        name = "add_to_tally",
        verb = "Add",
        target = "{amount} to the tally",
        description = "Add an amount to the running tally and return the new total.",
        read_only
    )]
    async fn add(&self, args: AddArgs) -> Result<Total, ToolFault> {
        let mut total = self.0.lock().await;
        *total += args.amount;
        Ok(Total { total: *total })
    }
}

#[cfg(test)]
mod golden_schemas;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // First: the program is also the launcher of the sandbox its `bash`
    // commands run in (`docs/design/sandbox.md`).
    lulu_sdk::capabilities::io::sandbox::enter();
    let (mut model, mut base_url, mut protocol, mut prompt) =
        ("openai:local".to_owned(), None, None, Vec::new());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--model" => model = args.next().ok_or("--model needs PROVIDER:ID")?,
            "--base-url" => base_url = Some(args.next().ok_or("--base-url needs a URL")?),
            "--protocol" => {
                let text = args.next().ok_or("--protocol needs a protocol")?;
                protocol = Some(text.parse::<BackendProtocol>()?);
            }
            _ => prompt.push(arg),
        }
    }
    let model: ModelRef = model.parse()?;
    let mut agent = lulu_sdk::builder()
        .model(model.clone())
        .tool(Tally::default().add_tool());
    if base_url.is_some() || protocol.is_some() {
        let settings = ProviderConfig {
            protocol,
            base_url,
            ..ProviderConfig::default()
        };
        agent = agent.provider(model.provider.clone(), settings);
    }
    // Building runs the capabilities' setup: keep it off the async workers.
    let bundle = tokio::task::spawn_blocking(move || agent.build()).await??;
    let context = bundle.stateless_context();
    let request = RunRequest::prompt(&prompt.join(" "));
    let run = bundle.runner.run_request(context, request).await?;
    match run.end {
        RunEnd::Output(answer) => println!("{answer}"),
        RunEnd::Deferred(calls) => println!("{} tool call(s) need approval", calls.len()),
        RunEnd::Incomplete(ending) => return Err(ending.notice().into()),
    }
    Ok(())
}
