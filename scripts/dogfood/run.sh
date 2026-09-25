#!/usr/bin/env bash
# Roadmap check 7: ask lulu, on this repository and the configured model,
# which crates keep a long conversation within the context window, and pass
# only when the answer names both the context budget's crate
# (capabilities-core) and the compaction capability.
#
#   scripts/dogfood/run.sh [RUNS]
#
# RUNS (default 1) repeats the question, since a small model is not
# deterministic, and prints a tally. MODEL=provider:id overrides the model
# from ~/.lulu/config.yaml. Exits 0 only when every run passed.
set -euo pipefail

runs="${1:-1}"
question="which crates keep a long conversation within the model's context window"
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"

cargo build --quiet -p lulu
lulu="$root/target/debug/lulu"
model_args=()
if [[ -n "${MODEL:-}" ]]; then
    model_args=(-m "$MODEL")
fi

passed=0
for run in $(seq 1 "$runs"); do
    echo "── run $run/$runs: $question"
    answer="$("$lulu" ${model_args[@]+"${model_args[@]}"} -1 "$question" 2>&1)" || true
    echo "$answer"
    lower="$(printf '%s' "$answer" | tr '[:upper:]' '[:lower:]')"
    missing=()
    grep -Eq 'capabilities[-_]core' <<<"$lower" || missing+=("capabilities-core")
    grep -q 'compaction' <<<"$lower" || missing+=("compaction")
    if ((${#missing[@]} == 0)); then
        echo "── run $run: PASS"
        passed=$((passed + 1))
    else
        echo "── run $run: FAIL (missing: ${missing[*]})"
    fi
done

echo "── dogfood: $passed/$runs passed"
((passed == runs))
