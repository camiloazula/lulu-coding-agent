# Thoughts that are not loops

The corpus the thought watch's stale meter is held to
(`run/stream/thought_watch/tests/`; the meter and its two bars are described
in [engines.md](../../../../../../docs/design/engines.md), "A thought that
repeats itself is stopped before its limit"). Each file is the text of one
thought, as a model might stream it, and `expected.tsv` says what the watch
does with it.

## What a file is

| Kind | Rows | What the tests hold |
|---|---|---|
| `not_a_loop` | 65 | Never cut, in any size of piece. The run stays at 60 words or fewer (its bar is 100) and the tally at 150 or fewer (its bar is 300); one row, the same 24-word verdict about 20 files, is only held to not being cut. |
| `over_the_line` | 6 | Not a loop, and cut all the same: where the line is. Each is cut by the bar its row names, at the byte it names. |
| `not_read` | 2 | A loop that names a new thing on every line, which the meter does not read; never cut. |

The 65 fall in groups: numeric traces, logs, diffs and tables (the thoughts a
digit-folding meter cut); lists of paths and numbered files; walks over files
with a template or the same verdict; real tool output (grep, `cargo test`, a
build's errors, a lockfile, `git show --stat`, eight tool schemas); server-sent
events of the two providers' wire shapes; a passage, a draft, a plan, a block of
code or the glossary's lines said again with a remark between; text in Chinese,
Japanese, Korean and Spanish; and thoughts written by hand.

Most of the text is material of this repository (its paths, its grep output, its
provider fixtures, its glossary and its code) copied when the corpus was made
and arranged to the shape a thought takes. The files named `thought_*.txt`, the
`*_written_by_hand.txt` ones, `two_hand_thoughts_in_one.txt` and everything
under `leads/` are written by hand, in the voice of a weak local model. None is
a recording of a session. (`bad_model_reasoning_step_weighs_case_x400.txt` is
the thought `run/tests/bad_model/reasoning.rs` streams.)

`leads/` holds four leads of about 225 words each, three English and one
Chinese, none of which repeats a run of four words. The tests of loops
(`thought_watch/tests/shapes.rs`) begin each loop with one, so that a loop
begins in a thought of real prose and the tests say where it began.

## `expected.tsv`

One line to a file, tab separated:

| Column | Holds |
|---|---|
| `file` | the file's name |
| `kind` | `not_a_loop`, `over_the_line` or `not_read` |
| `bytes` | its size |
| `verdict` | `not cut`, or `cut (stale run)` or `cut (stale tally)`; `(accepted)` marks a row the line is drawn at on purpose |
| `cut_at` | the bytes fed when the watch cut it, or `-` |
| `peak_run`, `peak_tally` | the most each bar counted, in words (`WatchView.stale`) |
| `name`, `note` | what it is, and why it is here |

The tests read the file (`thought_watch/tests/corpus.rs`) and check that it is
true: every row's peaks and cut are what the meter counts today, and every file
of the folder is in it and in the test's table. A change to the meter's bars
changes the rows it moves, and the diff of `expected.tsv` says which.
