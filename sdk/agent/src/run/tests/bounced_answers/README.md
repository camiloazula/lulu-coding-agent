# Bounced answers

Fixtures for the check of a sent-back answer's rewrite (`run/reply/bounce.rs`).

All six are recorded, from session `20261208-130513-…-1ead766d` (2026-12-08,
lulu on its own repository, Tiel-Coder-35B-A3B served by oMLX). In each of its
turns 2, 4 and 6 grounding's `before_finish` sent the final answer back once:

- `turnN_draft.txt` is the answer sent back, from the `draft` block of the
  turn's trace line. The trace keeps a draft cut at about 1.5 KB (`cut: true`),
  so each is the start of a longer answer: the real drafts were longer, which
  only makes the rewrites shorter by comparison.
- `turnN_rewrite.txt` is the answer the turn ended on, from the session's
  `.jsonl`. Turn 2's is cut before grounding's footer (`Note from lulu: …`),
  which the run adds under the answer and the model did not write.

Turn 6 is the case the check is for: the draft (findings, sent back for one
wrong line number) was replaced by a reply to the feedback, `You're right — I
cited the wrong line …`, with no tool call between. Turn 4's rewrite comes
after two reads and keeps most of a findings list; turn 2's comes after many
calls and is longer than the draft: neither is sent back. The texts are as
received.
