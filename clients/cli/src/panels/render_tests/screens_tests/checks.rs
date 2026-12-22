//! What every screen is held to: its golden, its roles in both modes, its keys, its box.

use super::*;

/// The first cell showing `text`.
fn cell_of(buffer: &Buffer, text: &str) -> ratatui::buffer::Cell {
    let want: Vec<String> = text.chars().map(String::from).collect();
    for y in 0..buffer.area.height {
        let row: Vec<String> = (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol().to_string())
            .collect();
        if let Some(x) = (0..row.len()).find(|x| row[*x..].starts_with(&want)) {
            return buffer[(u16::try_from(x).unwrap(), y)].clone();
        }
    }
    panic!("no {text:?}:\n{}", self::text(buffer));
}

/// The tokens `theme` paints `colour` with (`Reset`: none).
fn roles(theme: &Theme, colour: Color) -> Vec<Token> {
    Token::ALL
        .into_iter()
        .filter(|token| colour != Color::Reset && theme.get(*token) == colour)
        .collect()
}

/// `buffer`, drawn with `NO_COLOR`, as the colour drawing `colour` shows it:
/// a `█` is where nothing can paint a solid cell, and may be blanked only
/// where `colour` has a space on a background there.
fn blank_solid_cells(screen: Screen, buffer: &Buffer, colour: &Buffer) -> Buffer {
    let mut blanked = buffer.clone();
    for (at, cell) in buffer.content().iter().enumerate() {
        if cell.symbol() != "█" {
            continue;
        }
        let (x, y) = buffer.pos_of(at);
        let painted = &colour[(x, y)];
        assert!(
            painted.symbol() == " " && painted.bg != Color::Reset,
            "{}: a `█` at ({x}, {y}) under NO_COLOR is {:?} on {:?} with colour",
            screen.as_str(),
            painted.symbol(),
            painted.bg
        );
        blanked[(x, y)].set_symbol(" ");
    }
    blanked
}

/// `golden` with the two folders a screen spells the platform's way: the
/// approval's and the file picker's have `\` on Windows. A golden is one text,
/// and both spellings are as wide.
fn spelled_here(screen: Screen, golden: String) -> String {
    match screen {
        Screen::Approval => {
            golden.replace("in /work/lulu-coding-agent", question_tests::IN_RUN_FOLDER)
        }
        Screen::Files => golden.replace(
            "in ~/Development/lulu-coding-agent",
            palette_tests::IN_PICKED_FOLDER,
        ),
        _ => golden,
    }
}

/// Each screen at its size, in dark and light, 24-bit and 256-colour, and
/// with `NO_COLOR`: its text is its golden's (under `NO_COLOR` a solid cell,
/// which has no background to show, is a `█` and reads as the blank it is
/// with colour: see [`blank_solid_cells`]), it paints only its theme's tokens (nothing
/// under `NO_COLOR`), and the cursor is where dark left it.
#[test]
fn every_screen_matches_its_golden_in_every_theme() {
    for screen in Screen::ALL {
        let golden = std::fs::read_to_string(screen.golden())
            .unwrap_or_else(|error| panic!("{}: {error}; bless the goldens", screen.as_str()));
        let golden = spelled_here(screen, golden);
        let (colour, cursor) = with_theme(Theme::default(), || screen.draw());
        for (mode, depth) in [
            (Background::Dark, Depth::TrueColor),
            (Background::Light, Depth::TrueColor),
            (Background::Dark, Depth::Ansi256),
            (Background::Light, Depth::Ansi256),
            (Background::Dark, Depth::None),
        ] {
            let case = format!("{} {mode:?} {depth:?}", screen.as_str());
            let theme = Theme::new(mode, depth, DiffPalette::Standard);
            let (buffer, at) = with_theme(theme, || screen.draw());
            let size = screen.size();
            assert_eq!(buffer.area, Rect::new(0, 0, size.width, size.height));
            let shown = if depth == Depth::None {
                text(&blank_solid_cells(screen, &buffer, &colour))
            } else {
                text(&buffer)
            };
            assert_eq!(shown, golden, "{case}");
            assert_eq!(at, cursor, "{case}");
            for colour in painted(&buffer) {
                assert!(
                    depth != Depth::None && !roles(&theme, colour).is_empty(),
                    "{case}: {colour:?} is not a token"
                );
            }
        }
    }
}

/// Dark and light draw each screen with the same roles: every cell's
/// foreground and background are the same token (or both unpainted) and
/// carry the same modifiers, and the mockup's marked cells are in their
/// tokens.
#[test]
fn every_screen_draws_the_same_roles_in_dark_and_light() {
    let dark = Theme::default();
    let light = Theme::new(Background::Light, Depth::TrueColor, DiffPalette::Standard);
    let mut wrong = Vec::new();
    for screen in Screen::ALL {
        let (dark_buffer, _) = with_theme(dark, || screen.draw());
        let (light_buffer, _) = with_theme(light, || screen.draw());
        for (at, (dark_cell, light_cell)) in dark_buffer
            .content()
            .iter()
            .zip(light_buffer.content())
            .enumerate()
        {
            let case = format!("{} cell {at} {:?}", screen.as_str(), dark_buffer.pos_of(at));
            assert_eq!(dark_cell.modifier, light_cell.modifier, "{case}");
            for (dark_colour, light_colour) in
                [(dark_cell.fg, light_cell.fg), (dark_cell.bg, light_cell.bg)]
            {
                let (dark_roles, light_roles) =
                    (roles(&dark, dark_colour), roles(&light, light_colour));
                let same = if dark_roles.is_empty() {
                    light_roles.is_empty()
                } else {
                    dark_roles.iter().any(|token| light_roles.contains(token))
                };
                assert!(
                    same,
                    "{case}: {dark_roles:?} in dark, {light_roles:?} in light"
                );
            }
        }
        for theme in [dark, light] {
            let (buffer, _) = with_theme(theme, || screen.draw());
            for (text, paint) in screen.marks() {
                let cell = cell_of(&buffer, text);
                let painted = match *paint {
                    Paint::Fg(token) => cell.fg == theme.get(token),
                    Paint::Bg(token) => cell.bg == theme.get(token),
                    Paint::Bold(token) => {
                        cell.fg == theme.get(token) && cell.modifier.contains(Modifier::BOLD)
                    }
                };
                if !painted {
                    wrong.push(format!(
                        "{} {text:?}: {paint:?}, drawn {:?} on {:?} {:?}",
                        screen.as_str(),
                        roles(&theme, cell.fg),
                        roles(&theme, cell.bg),
                        cell.modifier
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Every key phrase the keymap draws, as a hint draws it (`key action`, from
/// `hint_spans`): each binding, each choice and each app key of every
/// context: the input in every state, the file picker, a question, a
/// sheet, a field and the detail view.
fn key_phrases() -> Vec<String> {
    use crate::keymap::{Action, InputState, Keymap};
    let mut keymaps: Vec<Keymap> = InputState::every().into_iter().map(Keymap::input).collect();
    keymaps.push(Keymap::file_picker());
    for esc in [Action::Deny, Action::Close] {
        for session in [false, true] {
            keymaps.push(Keymap::approval(esc, session));
        }
    }
    for esc in [Action::Keep, Action::Close] {
        keymaps.push(Keymap::confirmation(esc));
    }
    keymaps.push(Keymap::sheet(crate::panels::sheet::KEYS.to_vec()));
    keymaps.push(crate::panels::sheet::field_keymap());
    keymaps.extend([Keymap::detail(false), Keymap::detail(true)]);
    let mut phrases: Vec<String> = keymaps
        .iter()
        .flat_map(|keymap| {
            keymap
                .bindings()
                .iter()
                .chain(keymap.choices())
                .chain(keymap.app_keys())
                .map(|binding| {
                    let spans = crate::keymap::hint_spans(*binding);
                    format!(
                        "{}{}{}",
                        spans[0].content, spans[1].content, spans[2].content
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect();
    phrases.sort();
    phrases.dedup();
    phrases
}

/// A diff's fold row, `… 21 more lines  ctrl+o expand`: content that
/// opens that diff where it stands, not the chrome's key.
fn is_fold_row(row: &str) -> bool {
    row.trim()
        .strip_prefix("… ")
        .and_then(|rest| rest.strip_suffix(" more lines  ctrl+o expand"))
        .is_some_and(|count| !count.is_empty() && count.chars().all(|ch| ch.is_ascii_digit()))
}

/// How many times each key phrase is drawn in `rows`, a fold row left out.
/// A sheet's way out (`esc close`, `esc back`) is drawn on its title row and
/// again on its keys row, by design, so it is not counted.
fn key_counts(rows: &[String]) -> Vec<(String, usize)> {
    key_phrases()
        .into_iter()
        .filter(|phrase| phrase != "esc close" && phrase != "esc back")
        .map(|phrase| {
            let times = rows
                .iter()
                .filter(|row| !is_fold_row(row))
                .map(|row| row.matches(&phrase).count())
                .sum();
            (phrase, times)
        })
        .collect()
}

/// A key is drawn once in a frame: of the hint row, the status row's slot,
/// the live line and the cards' keys rows, none says what another says, on
/// every screen the goldens cover. The keys come from the keymap, not from a
/// list. The exceptions are a diff's fold row (`ctrl+o expand`, content that
/// opens that diff where it stands) and a sheet's way out (`esc close`,
/// `esc back`: its title row and its keys row both say it).
#[test]
fn no_key_is_drawn_twice_on_a_screen() {
    for screen in Screen::ALL {
        let (buffer, _) = screen.draw();
        let rows: Vec<String> = (0..buffer.area.height)
            .map(|y| row_at(&buffer, y))
            .collect();
        for (phrase, times) in key_counts(&rows) {
            assert!(
                times <= 1,
                "{}: `{phrase}` is drawn {times} times: {rows:#?}",
                screen.as_str()
            );
        }
    }
}

/// The same for states the goldens do not draw: a new session's hint row (the
/// slot offers nothing it draws), a turn running (the live line says
/// `esc stop`, the slot does not), a `!cmd` going between turns (the slot
/// says `esc stop`), a step to open, and the shell card and the aside card
/// both up (`esc` is the shell card's: it says `esc skip`, the aside card
/// does not say it again).
#[test]
fn no_key_is_drawn_twice_in_the_other_states() {
    let phrases_at = |app: &mut App| -> (Vec<String>, Vec<(String, usize)>) {
        let buffer = live_area_buffer(app, 120);
        let rows: Vec<String> = (0..buffer.area.height)
            .map(|y| row_at(&buffer, y))
            .collect();
        let counts = key_counts(&rows);
        (rows, counts)
    };
    let count = |counts: &[(String, usize)], phrase: &str| {
        counts
            .iter()
            .find(|(key, _)| key == phrase)
            .map_or(0, |(_, times)| *times)
    };
    /// A state: its name, the app, and the key phrases drawn once in it.
    type State<'a> = (&'a str, App, Vec<(&'a str, usize)>);
    let mut states: Vec<State> = Vec::new();
    // A new session: the hint row has `? keys`, and the slot none.
    states.push(("a new session", new_session(0), vec![("? keys", 1)]));
    // A turn running on a session in use: the live line's `esc stop` alone,
    // and the slot's `? keys`.
    let mut running = on_model(0);
    running.start_stream();
    states.push((
        "a turn running",
        running,
        vec![("esc stop", 1), ("? keys", 1)],
    ));
    // A `!cmd` going between turns: the slot's `esc stop`.
    let mut command = on_model(0);
    drop(command.shell.start(
        "sleep 1".to_string(),
        PathBuf::from("."),
        Duration::from_secs(1),
    ));
    states.push(("a !cmd going", command, vec![("esc stop", 1)]));
    // A step to open: the slot's `ctrl+o expand`, the live line's `esc stop`.
    states.push((
        "a step to open",
        working(FULL),
        vec![("ctrl+o expand", 1), ("esc stop", 1)],
    ));
    // Both cards up: `esc skip` once, on the shell card's row.
    let mut cards = aside();
    cards.shell_run_finished(crate::turn::local_tool_block(
        crate::turn::step::LOCAL_RUN,
        serde_json::json!({ "value": "ls" }),
        ToolStatus::Done,
        "out",
        Some(5),
    ));
    states.push(("both cards", cards, vec![("esc skip", 1)]));
    for (name, mut app, expected) in states {
        let (rows, counts) = phrases_at(&mut app);
        for (phrase, times) in &counts {
            assert!(*times <= 1, "{name}: `{phrase}` {times} times: {rows:#?}");
        }
        for (phrase, times) in expected {
            assert_eq!(
                count(&counts, phrase),
                times,
                "{name}: `{phrase}`: {rows:#?}"
            );
        }
    }
}

/// Every screen has its status line: the last row inside the input box, or,
/// with a sheet, the palette or the file picker open, that list in its place
/// (the box has no status line then, and its bottom border is the last row);
/// or the last row drawn in the detail view, which has no box; and the
/// cursor, when shown, is on screen.
#[test]
fn every_screen_has_its_status_line_or_its_list_in_the_box() {
    for screen in Screen::ALL {
        let (buffer, cursor) = screen.draw();
        let rows: Vec<String> = (0..buffer.area.height)
            .map(|y| row_at(&buffer, y))
            .collect();
        let is_status = |row: &str| {
            ["‖ Manual", "ϟ Auto", "» Bypass"]
                .iter()
                .any(|mode| row.starts_with(&format!("  {mode}   ")))
                && row.contains('%')
        };
        let last = match rows.iter().rposition(|row| row.starts_with("│ ❯")) {
            Some(prompt) => {
                let bottom = rows[prompt..]
                    .iter()
                    .position(|row| row.starts_with('╰'))
                    .map_or(rows.len(), |at| prompt + at);
                blank_sides(&rows[bottom - 1])
            }
            None => rows
                .iter()
                .rev()
                .find(|row| !row.is_empty())
                .cloned()
                .unwrap_or_default(),
        };
        if screen.lists() {
            // The list is under the box's rule, and the box's bottom border is
            // the last row drawn.
            assert!(
                rows.iter().any(|row| row.starts_with('├')),
                "{}: no rule: {rows:#?}",
                screen.as_str()
            );
            assert!(
                rows.iter()
                    .rfind(|row| !row.is_empty())
                    .is_some_and(|row| row.starts_with('╰')),
                "{}: {rows:#?}",
                screen.as_str()
            );
            assert!(
                !rows.iter().any(|row| is_status(&blank_sides(row))),
                "{}: no status line beside a list: {rows:#?}",
                screen.as_str()
            );
            assert!(!last.trim().is_empty(), "{}: {rows:#?}", screen.as_str());
        } else {
            assert!(is_status(&last), "{}: {last}", screen.as_str());
        }
        if let Some(cursor) = cursor {
            assert!(
                buffer.area.contains(cursor),
                "{}: {cursor:?}",
                screen.as_str()
            );
        }
    }
}

/// Rewrite the goldens from what the screens draw now (dark, 24-bit).
#[test]
#[ignore = "writes the golden screens; run it when a change to them is intended"]
fn bless_the_golden_screens() {
    for screen in Screen::ALL {
        let (buffer, _) = with_theme(Theme::default(), || screen.draw());
        let path = screen.golden();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text(&buffer)).unwrap();
    }
}
