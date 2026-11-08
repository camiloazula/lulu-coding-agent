---
name: path-hygiene
description: Keep home folders out of answers and delete files without rm -rf. Use when you write a path, delete files or folders, or quote a tool result.
---

# Path hygiene

Use this when you name a path in an answer or remove files.

## Paths in answers

- Write a path inside the home folder as `~/...`, not `/Users/<name>/...` or
  `/home/<name>/...`.
- Prefer a path relative to the project: `src/main.rs`, not an absolute one.

## Deleting

- This project refuses `rm -rf`. Do not retry it in another spelling.
- Remove one named file with `rm <file>`, or one empty folder with `rmdir`.
- To clear a folder, list what is in it first, then remove the items you mean
  to remove, one command each.
- If a command is refused, say so and ask what to do. Do not look for a way
  around the refusal.
