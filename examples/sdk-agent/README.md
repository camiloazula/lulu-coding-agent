# sdk-agent

A local agent in about 50 lines, built on [`lulu-sdk`](../../sdk/lulu-sdk)
alone: Lulu's default capabilities (files and shell, the permission gate,
grounding, and the rest that need nothing outside the machine) plus one tool
of its own, `add_to_tally`, declared with `#[tool]`: a running total kept
across the model's calls. Its only crate from this repository is
`lulu-sdk`; `clients/cli/tests/architecture.rs` checks it.

## Run it

```sh
# one turn against a local OpenAI-compatible server
cargo run -p sdk-agent -- --model openai:my-model --base-url http://localhost:8000/v1 Add 2 and then 3 to the tally

# the same server under a name of your own: the provider says its protocol
cargo run -p sdk-agent -- --model "Local Llama:my-model" --protocol openai-compatible --base-url http://localhost:8000/v1 Add 2 and then 3 to the tally
```

It runs one turn and prints the answer. Nothing is read from or written to
`~/.lulu`: the model and its endpoint come from the command line, and with no
storage directory the memory capability keeps nothing. The file and shell
tools work in the directory you start it from, and a call that writes ends
the run for approval instead of running.

`tests/turn.rs` runs the binary against a loopback fake model: the fake calls
`add_to_tally` twice, then answers with the total the tool returned.
