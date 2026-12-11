# The app design ("calm desktop")

Where the build departs from the first design, the section that describes it
says how and why.

The first design was a canvas of eleven mockup boards, dark and light; the
screenshot tests replaced them (§11). A change to what the app draws changes
this design, the code and its screenshot references together, as
[tui.md](tui.md) is the TUI's spec.

The app is the fourth frontend. It depends on `sdk/` and `capabilities/`
only, as `clients/acp` does, never on `clients/cli`; it is drawn by GPUI
through `gpui-kit` (pinned exactly, as in Coco), all Rust, no web view.
[frontends.md](frontends.md) holds: every frontend shows a turn the same
way, and the words every client says come from `agent::present`.

The design is split by topic under `docs/design/app/`. A section keeps its number
in its file, so `app.md §N` and `app.md §N.M` name the section the list below
sends you to.

- §1 Goals → [app/foundations.md](app/foundations.md)
- §2 What the terminal decided, and the window undoes → [app/foundations.md](app/foundations.md)
- §3 Principles → [app/foundations.md](app/foundations.md)
- §4 Tokens → [app/foundations.md](app/foundations.md)
- §5 Icons → [app/foundations.md](app/foundations.md)
- §6 Keys, the mouse, the system → [app/layout.md](app/layout.md)
- §7 Layout → [app/layout.md](app/layout.md)
- §8 Formats and wording → [app/layout.md](app/layout.md)
- §9 Components → [app/components.md](app/components.md)
- §10 Commands, Settings and Help → [app/settings.md](app/settings.md)
- §11 Screens → [app/screens.md](app/screens.md)
- §12 What the window adds, and what it does not → [app/screens.md](app/screens.md)
- §13 Sessions → [app/sessions.md](app/sessions.md)
- §14 Review → [app/review.md](app/review.md)
- §15 The transcript → [app/transcript.md](app/transcript.md)
- §16 The Trace view → [app/trace.md](app/trace.md)
- Sources of the sessions sidebar → [app/sessions.md](app/sessions.md#sources-of-the-sessions-sidebar)
