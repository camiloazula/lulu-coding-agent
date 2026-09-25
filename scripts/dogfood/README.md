# Dogfood gate

Roadmap check 7: lulu, running the local model on this repository, answers
"what is the crate for memory management" by naming both the context
budget in `capabilities-core` and the compaction capability. It needs a
model, so it runs by hand and its output goes in the pull request, not in
CI.

`run.sh` builds `lulu`, runs the question one-shot (`lulu -1`) from the
repository root, prints each answer, and passes a run only when the answer
names `capabilities-core` (or `capabilities_core`) and `compaction`. One-shot
denies every approval, so the model can read and search but not run `bash`.

```bash
scripts/dogfood/run.sh 3
```

It uses the model in `~/.lulu/config.yaml`; set `MODEL=provider:id` to pick
another, for example a local server behind the `openai` provider's
`base_url`. Each run is saved as a session like any other one-shot.
Expected: every run ends `PASS`, and the last line reads
`dogfood: 3/3 passed`.
