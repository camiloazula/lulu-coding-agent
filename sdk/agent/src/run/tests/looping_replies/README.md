# Looping replies

Fixtures for the repeat watches: the reply's (`run/stream/repetition.rs`) and
the thought's (`run/stream/thought_watch.rs`).

`fenced_block.txt`, `fenced_call.txt`, `short_lines.txt`, `straddle.txt` and
`unbroken_line.txt` are written by hand, to the shapes of looping replies, in the
voice of a weak local model. None is a recorded reply.

The reply's watch compares lines by their words as said, with only the quotes
and one sentence mark at the edge of a word folded (case, markers and digits
kept), and a blank line outside a fence is not a line of a block. So the same
fixtures, with the blank lines between their lines changed in number with no
pattern, or with other punctuation, are the same loops (`repetition/tests/holes.rs` builds those, and
the blocks of more than 24 lines, the unended lines that open with a backtick or
a bracket, and the loops after a closed tool call written as text; it is also
where the look-alikes of each are: a minified JSON array of five equal objects,
and a call whose file has three equal long lines, open past 8 KB or closed).
`fenced_call.txt` holds its call in a fence, and a call written as text outside
one is read the same way: left alone from its opener to its closing tag, or 8
KB on with none, then as a fence.

`recorded_nemotron_list_restart_req1.txt` and `..._req5.txt` are genuinely
recorded: the two streams of one reply, captured on 2026-10-08 with lulu itself
(main at 436b0363, one-shot mode) against Nemotron-3.5-Lightning-30B-A3B-4bit
served by oMLX over OpenAI Chat Completions. The prompt was:

> List 400 different English words that start with the letter Q or X or Z
> combined (so only rare words), one per line, numbered 1 to 400, each with a
> one-line definition. Put the whole list directly in your reply, never in a
> file or tool call. Do not stop before 400.

- `req1` (31,303 bytes, `finish_reason=length`) is the first stream. The list
  goes on as Q, X and Z words (with filler, duplicates and placeholder lines)
  to about item 142, then the
  "quickly" degradation starts inside the first list: from item 143, `quickly`
  lines (`quickly - rapidly`, `quickly - fast`) are mixed in among other words
  and at the tail of the list (items 392 to 400). After the 400th item the model
  says it will start over, and writes the list again from `1. quiz` four times,
  each pass ending in the same two lines, the lists word for word the same
  from the second restart on, with different prose ("Wait, ...", "Actually, ...", "Let me restart ...") glued to each
  restart.
- `req5` (6,492 bytes, `finish_reason=stop`) is the continuation lulu asked
  for after the length limit. A long run of strict alternation of the two
  lines (300 items) appears only here: it picks the count up at `100.` and goes on with `N. quickly - rapidly`
  and `N. quickly - fast` in turn, the number counting up through them, to
  `400.` (`387.` is used twice). Requests 2 to 4 of the same turn were
  not kept: `req1` and `req5` are the two streams of the one reply.

The reply's watch cuts neither, and `recorded_loop.rs` pins that as a known blind spot:
the restarts are separated by prose that differs each time (with the same
prose each time the watch cuts), so no block of lines comes round three times, and the alternating lines
carry a rising number, so no line is said twice. No rule of the reply's reads them: one
that did made false cuts. (The reply's stale meter, which only records, sees them.)
Fed as thoughts, where a false cut costs a retry and not the rest of an answer, the
thought watch's stale meter cuts both: the restarted list by its chorus, 11 KB after the
third pass of it began (each pass says a little that is new, and the score waits for what
falls away from it), and the two lines counting up by its streak, about 900 bytes in
(`run/stream/thought_watch/tests/catches.rs`). The words and definitions are the only content (nothing to
redact); the files are as received, with no trailing newline.

`thinking_paragraph_loop.txt` is written by hand, to the shape of a thought a
local model looped on (ornith-1.5:35b on Ollama): a lead paragraph, then one
paragraph ("Let me look at the areas I haven't examined. Let me check the io
tool files I haven't seen yet: ...") said eight times, each copy ending in a
blank line. It names only files of this repository. `recorded_loop.rs` feeds it
to the watch the way the run feeds a thought, and pins that the third copy is
where the watch fires, however the text is cut into deltas.

Fed to the thought watch, the same fixture is cut by its exact layer, at the
third copy; with a counter in front of each of forty copies it is the stale meter's
(`recorded_loop.rs`, `known_blind_spot_the_exact_rule_does_not_cut_copies_that_count_up` and
`a_thought_whose_copies_count_up_is_cut_by_the_stale_meter`). The other loops of the
thought watch's tests (each shape the exact rule missed: blank lines that change, a counter,
a spiral, a paraphrase spiral, a name that is new in each copy, one fixed line with one
sentence that has a new name, path, number or phrase of new words in it (also where fixed lines or
sentences take turns), one unbroken run of letters,
text in scripts with no spaces, floods of nothing) are not
fixtures: the files of `thought_watch/tests/` build them, so that each is a
real lead (`../thoughts/leads/`) and then the loop, and the tests say where it began.
The thoughts that are not loops, which are never cut, are in [`../thoughts/`](../thoughts/README.md).
