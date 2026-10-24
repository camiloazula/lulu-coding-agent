//! The Help sheet (`app.md` §10): four sections on the left under a search
//! field and the section's list on the right, drawn inside the sheet the
//! window hosts (`views::shell`'s `sheet`). Keys (every binding by context,
//! the key first on each row), Commands (every slash command with its key,
//! alias and description) and What each tool does (each tool's label and
//! description from its own metadata) are what the search narrows, together:
//! with text in the field the list is the rows all three keep, grouped by
//! section. About shows the mark, the version and the tagline, and is not
//! searched.
//!
//! What it lists is `crate::help`'s, read from the keymap, the command enum
//! and the started agent's tools; this draws it.

use gpui_kit::component::input::InputState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};

use gpui::uniform_list;

use super::keycap::keycap;
use super::shell::{self, Close, SECTIONS_WIDTH};
use crate::catalog::Catalog;
use crate::help::{self, Section};
use crate::icons::Page;
use crate::theme::{mono, tokens, Tokens};
/// The width the key at the head of a row is given, so the words line up.
const KEY_WIDTH: f32 = 64.;
/// The height of a row of the notices list.
const ROW_HEIGHT: f32 = 17.;

/// Open the Help sheet on `section` over the main window, or show `section`
/// in the one that is up (replacing Settings if it is the sheet up). Done once
/// the update that asked is over: the asking may be the window's own.
pub fn open(section: Section, cx: &mut App) {
    cx.defer(move |cx| shell::open_help(section, cx));
}

/// The Help sheet, if it is the sheet up.
#[must_use]
pub fn current(cx: &App) -> Option<Entity<HelpSheet>> {
    shell::help_up(cx)
}

/// The Help page, drawn inside the sheet.
pub struct HelpSheet {
    section: Section,
    search: Entity<InputState>,
    query: String,
    _subscription: Subscription,
}

impl EventEmitter<Close> for HelpSheet {}

impl HelpSheet {
    pub fn new(section: Section, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let subscription = cx.observe(&search, |this, search, cx| {
            this.query = search.read(cx).value().to_string();
            cx.notify();
        });
        let this = Self {
            section,
            search,
            query: String::new(),
            _subscription: subscription,
        };
        // Letters narrow the lists from the first key (§6).
        let taking = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            if let Some(help) = taking.upgrade() {
                help.update(cx, |help, cx| help.take_keyboard(window, cx));
            }
        });
        this
    }

    /// The keyboard goes to the search field, whichever section is on show
    /// (About included), so letters narrow at once and `esc` and `⌘W` are the
    /// sheet's.
    fn take_keyboard(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |search, cx| search.focus(window, cx));
    }

    /// Show `section`, with the search cleared. The search keeps the keyboard
    /// it took when the sheet opened: clicking a section does not move it.
    pub fn show(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.section = section;
        if !self.query.is_empty() {
            self.set_search("", window, cx);
        }
        self.take_keyboard(window, cx);
        cx.notify();
    }

    /// `esc`: clear the search, then close the sheet (§6.2).
    pub(in crate::views) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.query.is_empty() {
            self.close(cx);
        } else {
            self.set_search("", window, cx);
        }
    }

    /// Close the sheet: it tells the window, which takes it away. `esc`, `⌘W`,
    /// the `×` and a press on the scrim end here.
    pub(in crate::views) fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(Close);
    }

    /// The search field's text, for a test.
    #[must_use]
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Whether the search field has the keyboard, for a test.
    #[must_use]
    pub fn search_focused(&self, window: &Window, cx: &App) -> bool {
        gpui_kit::Focusable::focus_handle(&self.search, cx).is_focused(window)
    }

    /// The section on show, for a test.
    #[must_use]
    pub fn section(&self) -> Section {
        self.section
    }

    /// Narrow the lists to `query`, as typing in the search field does.
    pub fn set_search(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.query = query.to_string();
        self.search
            .update(cx, |search, cx| search.set_value(query, window, cx));
        cx.notify();
    }
}

/// A group's heading: small caps in `hint`.
fn heading(text: &str, t: &Tokens) -> impl IntoElement {
    div()
        .pt(px(10.))
        .pb(px(4.))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.hint)
        .child(text.to_uppercase())
}

/// One row: the key first (blank when it has none), the name, the
/// description, and a value at the right.
fn row(
    id: impl Into<gpui_kit::ElementId>,
    key: Option<&str>,
    name: impl IntoElement,
    description: impl IntoElement,
    value: &str,
    t: &Tokens,
) -> AnyElement {
    h_flex()
        .id(id)
        .test_support()
        .items_start()
        .gap(px(10.))
        .px(px(12.))
        .py(px(6.))
        .rounded(px(4.))
        .hover(|row| row.bg(t.raised))
        .child(
            div()
                .flex_none()
                .w(px(KEY_WIDTH))
                .flex()
                .justify_center()
                .children(key.map(|key| keycap(key.to_string(), t, true))),
        )
        .child(
            div()
                .flex_none()
                .w(px(190.))
                .font_weight(FontWeight::MEDIUM)
                .child(name),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(t.muted)
                .child(description),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(12.))
                .text_color(t.hint)
                .child(value.to_string()),
        )
        .into_any_element()
}

fn key_rows(query: &str, t: &Tokens) -> Vec<AnyElement> {
    let mut rows = Vec::new();
    for (context, keys) in help::key_groups(query) {
        rows.push(heading(context.name(), t).into_any_element());
        for (at, binding) in keys.into_iter().enumerate() {
            rows.push(row(
                (context.name(), at),
                Some(&binding.label()),
                binding.word(),
                binding.detail,
                "",
                t,
            ));
        }
    }
    rows
}

fn command_rows(query: &str, t: &Tokens) -> Vec<AnyElement> {
    help::command_rows(query)
        .into_iter()
        .enumerate()
        .map(|(at, command)| {
            let name = match command.usage {
                Some(usage) => format!("{} {usage}", command.name),
                None => command.name.clone(),
            };
            row(
                ("command", at),
                command.key.as_deref(),
                name,
                command.description,
                &command.aliases,
                t,
            )
        })
        .collect()
}

fn tool_rows(
    catalog: &Catalog,
    query: &str,
    t: &Tokens,
    family: gpui_kit::SharedString,
) -> Vec<AnyElement> {
    help::tool_rows(&catalog.tools, query)
        .into_iter()
        .enumerate()
        .map(|(at, tool)| {
            h_flex()
                .id(("tool", at))
                .test_support()
                .items_start()
                .gap(px(10.))
                .px(px(12.))
                .py(px(6.))
                .rounded(px(4.))
                .hover(|row| row.bg(t.raised))
                .child(
                    div()
                        .flex_none()
                        .w(px(150.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(tool.label.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(t.muted)
                        .child(tool.description.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .font_family(family.clone())
                        .text_size(px(11.5))
                        .text_color(t.hint)
                        .child(tool.name.clone()),
                )
                .into_any_element()
        })
        .collect()
}

/// About: the mark, the name and version, the tagline, and under them the
/// third-party notices the release ships, a list that scrolls.
fn about(t: &Tokens, family: gpui_kit::SharedString) -> AnyElement {
    let about = help::about();
    v_flex()
        .id("about")
        .test_support()
        .size_full()
        .items_center()
        .gap(px(10.))
        .pt(px(20.))
        .child(
            div()
                .id("mark")
                .test_support()
                .size(px(64.))
                .rounded(px(16.))
                .border_1()
                .border_color(t.line)
                .bg(t.surface)
                .flex()
                .items_center()
                .justify_center()
                .font_family(family.clone())
                .text_size(px(30.))
                .font_weight(FontWeight::BOLD)
                .text_color(t.accent)
                .child("❯"),
        )
        .child(
            div()
                .text_size(px(18.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(about.name),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(t.hint)
                .child(format!("Version {}", about.version)),
        )
        .child(div().text_color(t.muted).child(about.tagline))
        .child(notices(t, family))
        .into_any_element()
}

/// The notices file, one row per line, drawn lazily: it is thousands of lines.
fn notices(t: &Tokens, family: gpui_kit::SharedString) -> AnyElement {
    let rows = help::notices_rows();
    let count = rows.len();
    let (text, line) = (t.muted, t.line);
    v_flex()
        .id("notices")
        .test_support()
        .w_full()
        .flex_1()
        .min_h_0()
        .mt(px(10.))
        .border_t_1()
        .border_color(line)
        .font_family(family)
        .text_size(px(12.))
        .text_color(text)
        .child(
            uniform_list("notices-rows", count, move |range, _, _| {
                range
                    .map(|at| {
                        div()
                            .h(px(ROW_HEIGHT))
                            .whitespace_nowrap()
                            .child(rows[at].clone())
                    })
                    .collect()
            })
            .size_full()
            .px(px(28.)),
        )
        .into_any_element()
}

/// A section's heading over the rows a search found in it.
fn found_heading(text: &str, t: &Tokens) -> AnyElement {
    div()
        .mt(px(14.))
        .pb(px(5.))
        .border_b_1()
        .border_color(t.line)
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.to_string())
        .into_any_element()
}

/// What a search found, Keys, Commands and What each tool does together, each
/// under its section's heading and only if it kept a row; nothing, as a line
/// saying so. About is not searched.
fn found_rows(
    catalog: &Catalog,
    query: &str,
    t: &Tokens,
    family: &gpui_kit::SharedString,
) -> Vec<AnyElement> {
    let mut rows = Vec::new();
    for (section, found) in [
        (Section::Keys, key_rows(query, t)),
        (Section::Commands, command_rows(query, t)),
        (Section::Tools, tool_rows(catalog, query, t, family.clone())),
    ] {
        if !found.is_empty() {
            rows.push(found_heading(section.name(), t));
            rows.extend(found);
        }
    }
    if rows.is_empty() {
        rows.push(
            div()
                .id("help-nothing")
                .test_support()
                .pt(px(14.))
                .px(px(12.))
                .text_color(t.hint)
                .child("No key, command or tool matches")
                .into_any_element(),
        );
    }
    rows
}

impl Render for HelpSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *tokens(cx);
        let family = mono(cx);
        let section = self.section;
        let searching = !self.query.trim().is_empty();
        // A search leaves the section on show for the rows it found, so
        // neither the foot nor a current section is drawn then.
        let foot = if searching {
            String::new()
        } else {
            section.foot()
        };
        // A sheet opened where no agent has started lists no tools.
        let catalog = cx.try_global::<Catalog>().cloned().unwrap_or_default();
        let list = if searching {
            found_rows(&catalog, &self.query, &t, &family)
        } else {
            match section {
                Section::Keys => key_rows("", &t),
                Section::Commands => command_rows("", &t),
                Section::Tools => tool_rows(&catalog, "", &t, family),
                Section::About => vec![about(&t, family)],
            }
        };
        let sections = v_flex()
            .id("help-sections")
            .test_support()
            .w(px(SECTIONS_WIDTH))
            .flex_none()
            .h_full()
            .bg(t.sunk)
            .border_r_1()
            .border_color(t.line)
            .child(shell::search_field("help-search", &self.search, &t))
            .child(
                v_flex()
                    .py(px(10.))
                    .children(Section::ALL.into_iter().enumerate().map(|(at, item)| {
                        let current = item == section && !searching;
                        let paint = if current { t.text } else { t.muted };
                        h_flex()
                            .id(("help-section", at))
                            .test_support()
                            .gap(px(10.))
                            .items_center()
                            .px(px(20.))
                            .py(px(7.))
                            .cursor_pointer()
                            .text_color(paint)
                            .border_l_2()
                            .border_color(if current { t.accent } else { t.clear() })
                            .when(current, |item| item.bg(t.raised))
                            .child(Page::Help(item).painted(paint).flex_none())
                            .child(item.name())
                            .on_click(
                                cx.listener(move |help, _, window, cx| help.show(item, window, cx)),
                            )
                    })),
            );
        let panel = v_flex()
            .id("help-panel")
            .test_support()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                div()
                    .id("help-list")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(28.))
                    .pt(px(8.))
                    .pb(px(16.))
                    .children(list),
            )
            .when(!foot.is_empty(), |panel| {
                panel.child(
                    div()
                        .flex_none()
                        .px(px(28.))
                        .py(px(10.))
                        .border_t_1()
                        .border_color(t.line)
                        .text_size(px(12.))
                        .text_color(t.hint)
                        .child(foot.clone()),
                )
            });
        // The sheet around it keeps the key context and the keys that close
        // it (`shell`'s `sheet`).
        h_flex()
            .id("help")
            .test_support()
            .size_full()
            .text_color(t.text)
            .text_size(px(13.))
            .child(sections)
            .child(panel)
    }
}
