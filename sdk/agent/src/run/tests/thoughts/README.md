# Thoughts that are not loops

The corpus the thought watch's stale meter is held to
(`run/stream/thought_watch/tests/`; the meter and its four bars are described
in [engines.md](../../../../../../docs/design/engines.md), "A thought that
repeats itself is stopped before its limit"). Each file is the text of one
thought, as a model might stream it, and `expected.tsv` says what the watch
does with it.

## What a file is

| Kind | Rows | What the tests hold |
|---|---|---|
| `not_a_loop` | 79 | Never cut, in any size of piece. The streak stays at 60 words or fewer (its bar is 100), the tally at 150 or fewer (its bar is 300), the chorus at 20 lines or fewer (its bar is 35) and the template bar at 20 lines or fewer (its bar is 40); eleven rows, the same 24-word verdict about 20 files, the tags `v1.N.0` thirty times, `cargo test --workspace` of 37 crates with half of them without tests (the chorus at 22), `jest` over 25 files (23), 20 drafted tests in a fence (25), a review of 30 files with three fixed lines and two sentences for each (28), 40 server-sent events that differ by one word (the template bar at 34), a question about each of 37 crates answered `No.` (31), a sentence about each of them over one fixed line (31), two sentences about each over two (31) and two sentences about each over the same one (31), are only held to not being cut. |
| `over_the_line` | 28 | Not a loop, and cut all the same: where the line is. Each is cut by the bar its row names, at the byte it names. |
| `not_read` | 2 | A loop that names a new thing on every line, which the meter does not read; never cut. |

The 79 fall in groups: numeric traces, logs, diffs and tables (the thoughts a
digit-folding meter cut); lists of paths and numbered files; walks over files
with a template or the same verdict, one fixed line under each of 120 short
headings, and over real paths of this repository, where the crate's directory
repeats on every row; real tool output (grep, `cargo test` and `jest`, a
build's errors, a lockfile, `git show --stat`, eight tool schemas); server-sent events of the two providers' wire shapes; a passage, a
draft, a plan, a block of code or the glossary's lines said again with a remark
between; a walk with a sentence for each heading over one fixed line, the same
with two sentences over two or over the same one, a review of files with three fixed lines and two
sentences for each, and a
question about each of many things with the same answer; text in Chinese,
Japanese, Korean and Spanish; and thoughts written by hand. The 28 that are cut are the walks and quotes the limits name: two or three
fixed lines under each heading of a checklist (`checklist_walk_*` and
`short_heading_walk_*`; one fixed line under a heading that is a name is not
cut), a real grep of 25 lines
quoted four times, a plan said five times, a list of hosts and a log of days
that count up, the walks over real paths with a long remark, and what a tool or
a draft says in the same few lines for each of many things, the accepted cost of
the chorus (`cargo test --workspace` where no crate has tests, `jest` over 40
files, 25 drafted tests in a fence, a todo list restated, a function redrafted,
three lines of code quoted fifteen times), and the accepted cost of the template
bar, one fixed line and one sentence with a new name in it: a sentence heading
over 60 paths, a question about 60 of them answered `No.`, 60 compile errors with
the same help line, an access log with a health check between requests, 60
server-sent events that differ by one word, and a number search that says
`Not zero.` after each of 60 candidates.

Most of the text is material of this repository (its paths, its grep output, its
provider fixtures, its glossary and its code, and the paths `git ls-files
capabilities/` lists) copied when the corpus was made
and arranged to the shape a thought takes. The files named `thought_*.txt`, the
`*_written_by_hand.txt` ones, `two_hand_thoughts_in_one.txt` and everything
under `leads/` are written by hand, in the voice of a weak local model. None is
a recording of a session. (`bad_model_reasoning_step_weighs_case_x400.txt` is
the thought `run/tests/bad_model/reasoning.rs` streams.)

`leads/` holds four leads of about 225 words each, three English and one
Chinese, none of which repeats a run of four words, and none of which is cut. The tests of loops
(`thought_watch/tests/shapes.rs`) begin each loop with one, so that a loop
begins in a thought of real prose and the tests say where it began.

## `expected.tsv`

One line to a file, tab separated:

| Column | Holds |
|---|---|
| `file` | the file's name |
| `kind` | `not_a_loop`, `over_the_line` or `not_read` |
| `bytes` | its size |
| `verdict` | `not cut`, or `cut (stale streak)`, `cut (stale tally)`, `cut (stale chorus)` or `cut (stale template)`; `(accepted)` marks a row the line is drawn at on purpose |
| `cut_at` | the bytes fed when the watch cut it, or `-` |
| `peak_streak`, `peak_tally`, `peak_chorus`, `peak_template` | the most each bar counted, in words and for the chorus and the template bar in lines (`WatchView.stale`) |
| `name`, `note` | what it is, and why it is here |

The tests read the file (`thought_watch/tests/corpus.rs`) and check that it is
true: every row's peaks, size and cut are what the meter counts today, and every file
of the folder is in it and in the test's table. A change to the meter's bars
changes the rows it moves, and the diff of `expected.tsv` says which.
