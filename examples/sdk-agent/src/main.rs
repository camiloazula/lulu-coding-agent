//! A local agent on `lulu-sdk` alone: Lulu's default capabilities plus one
//! tool of its own. `cargo run -p sdk-agent -- [--model PROVIDER:ID]
//! [--base-url URL] PROMPT...` runs one turn and prints the answer.

use std::sync::Arc;

use lulu_sdk::prelude::*;
use tokio::sync::Mutex;

/// What to add to the tally.
#[derive(serde::Deserialize, JsonSchema)]
struct AddArgs {
    /// The amount to add; negative to subtract.
    amount: f64,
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
    async fn add(&self, args: AddArgs) -> Result<f64, String> {
        let mut total = self.0.lock().await;
        *total += args.amount;
        Ok(*total)
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (mut model, mut base_url, mut prompt) = ("openai:local".to_owned(), None, Vec::new());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--model" => model = args.next().ok_or("--model needs PROVIDER:ID")?,
            "--base-url" => base_url = Some(args.next().ok_or("--base-url needs a URL")?),
            _ => prompt.push(arg),
        }
    }
    let model: ModelRef = model.parse()?;
    let mut agent = lulu_sdk::builder()
        .model(model.clone())
        .tool(Tally::default().add_tool());
    if let Some(base_url) = base_url {
        let settings = ProviderConfig {
            base_url: Some(base_url),
            ..ProviderConfig::default()
        };
        agent = agent.provider(model.provider, settings);
    }
    // Building runs the capabilities' setup: keep it off the async workers.
    let bundle = tokio::task::spawn_blocking(move || agent.build()).await??;
    let context = bundle.stateless_context();
    let run = bundle.runner.run(context, &prompt.join(" "), &[]).await?;
    match run.end {
        RunEnd::Output(answer) => println!("{answer}"),
        RunEnd::Deferred(calls) => println!("{} tool call(s) need approval", calls.len()),
        RunEnd::Incomplete(ending) => return Err(ending.notice().into()),
    }
    Ok(())
}
