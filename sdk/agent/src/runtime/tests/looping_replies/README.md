# Looping replies

Fixtures for the repeat watch (`runtime/repetition.rs`, #207, #321).

`fenced_block.txt`, `fenced_call.txt`, `short_lines.txt`, `straddle.txt` and
`unbroken_line.txt` are written by hand, to the shapes the ticket names, in the
voice of a weak local model. None is a recorded reply.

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

The watch cuts neither, and `recorded_loop.rs` pins that as a known blind spot:
the restarts are separated by prose that differs each time (with the same
prose each time the watch cuts), so no block of lines comes round three times, and the alternating lines
carry a rising number, so no line is said twice. A rule that read them was tried
and dropped for false cuts (see `docs/backlog.md`, "Left by stopping a repeating
reply (#207)"). The words and definitions are the only content (nothing to
redact); the files are as received, with no trailing newline.

`thinking_paragraph_loop.txt` is written by hand, to the shape of a thought a
local model looped on (ornith-1.5:35b on Ollama): a lead paragraph, then one
paragraph ("Let me look at the areas I haven't examined. Let me check the io
tool files I haven't seen yet: ...") said eight times, each copy ending in a
blank line. It names only files of this repository. `recorded_loop.rs` feeds it
to the watch the way the run feeds a thought, and pins that the third copy is
where the watch fires, however the text is cut into deltas.
