# Conventions

This file holds what the code and `cargo` cannot tell you. Read it before you
change anything in this crate; its rules win on any conflict.

## What the crate is

`inventory` totals the stock lines of a warehouse export. A stock line is
`name,quantity`, such as `widget,4`. The crate has three modules: `parse`
turns one line into a name and a quantity, `report` totals a whole export, and
`config` holds the constants that talk to the warehouse server. There is no
binary; the crate is a library used by other tools in the company.

## Commands

Before you finish a change, run the tests:

```
cargo test
```

Run it from the crate root. The tests are fast, so run them after every
change, not once at the end. `cargo check --tests` is enough while you are
in the middle of a rename or a refactor and the tests cannot compile yet.
Formatting is `cargo fmt`; do not reformat files you did not change.

## Layout

- `src/lib.rs` only declares the modules. Put no logic there.
- `src/config.rs` holds every constant that is not private to one function.
  A new setting goes here, with a doc comment that says what it is for and
  its unit. Never write a number that means seconds, bytes or a count inline
  in another file.
- `src/parse.rs` holds the line parser. It returns `None` for a line it cannot
  read; it never panics and never prints.
- `src/report.rs` holds the totals. It skips lines that do not parse; it does
  not report them.
- `tests/` holds one integration test file per module, named after it. Add a
  test for a behaviour you change, in the file of its module.

## Style

- Public functions have a doc comment of one or two sentences that says what
  they do, not how.
- Prefer returning `Option` or `Result` to panicking. Do not use `unwrap` or
  `expect` outside tests.
- Names say what a thing is: `quantity`, not `q`; `total`, not `sum2`.
- Keep functions short enough to read at once. If a function needs a comment
  to explain a block, the block is probably a function.
- Do not add a dependency for something the standard library does. This
  crate has none today, and that is on purpose: it is built offline.
- A comment states a constraint the code cannot show, such as a unit or an
  order that matters. Do not write a comment that repeats the line below it.

## Changing a public name

A public function or constant is used by tools outside this crate. When you
rename one, change every use in this crate, including the tests, and say in
your answer that the name is part of the public interface so the caller can
update. Never leave the old name behind as an alias unless you are asked.

## Tests

- A test has one reason to fail, and its name says that reason in words:
  `parses_a_line_with_spaces`, not `test2`.
- A failing test is a report about the code. Fix the code. Change a test only
  when the behaviour it describes was wrong, and say so.
- Tests do not touch the network or the file system outside a temporary
  directory.

## Answering questions about the code

Read the file before you answer. Name the file and the item you read, and
quote no more than the line that matters. If you did not find something, say
that you did not find it; do not say it does not exist.

## Releases

The crate is versioned by the team that owns the warehouse server. Do not
change `version` in `Cargo.toml` and do not tag anything. A change to
`config.rs` that alters a timeout or a retry count is a behaviour change:
say so in your answer, with the old and the new value.

## Errors and bad input

An export comes from a person's spreadsheet, so it is untidy: stray spaces,
blank lines, a quantity that is not a number, a line with no comma. The
parser and the totals are tolerant on purpose. They skip what they cannot
read and carry on; one bad line must never lose the lines around it. If you
make the parser stricter, say so in your answer, because every tool that
reads exports will see the difference.

## Review checklist

Before you say a change is done, check each of these and say which you ran:

1. The tests pass, and you saw the command's output in this turn.
2. Every file you changed was needed for the task, and no other file changed.
3. No public name changed without every use of it being updated.
4. No number that means a time or a count was written inline.
5. The answer says what changed and what the verification showed, briefly.

## Things that look like mistakes and are not

- `parse_line` returns a `String` for the name, not a `&str`. The caller
  keeps the name after the export is dropped.
- `total` returns `u32`, not `u64`. A warehouse export never holds more than
  a few thousand lines of a few hundred units each.
- `timeout` builds a new `Duration` on every call. It is cheap, and the
  constant stays the single place the number lives.
