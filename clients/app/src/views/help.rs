//! The Help sheet (`app.md` §10): four sections on the left and the
//! section's list on the right, drawn inside the sheet the window hosts
//! (`views::shell`'s `sheet`). Keys
//! (every binding by context, the key first on each row) and Commands
//! (every slash command with its key, alias and description) take a filter;
//! What each tool does lists each tool's label and description from its own
//! metadata; About shows the mark, the version and the tagline.
//!
//! What it lists is `crate::help`'s, read from the keymap, the command enum
//! and the started agent's tools; this draws it.

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};

use gpui::uniform_list;

use super::keycap::keycap;
use super::shell::{self, Close, SECTIONS_WIDTH};
use crate::catalog::Catalog;
use crate::help::{self, Section};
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
    filter: Entity<InputState>,
    query: String,
    /// Where the keyboard rests on a section with no filter (About): the
    /// sheet's keys are its own wherever it is.
    rest: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<Close> for HelpSheet {}

impl HelpSheet {
    pub fn new(section: Section, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter =
            cx.new(|cx| InputState::new(window, cx).placeholder("type to narrow the list"));
        let subscription = cx.observe(&filter, |this, filter, cx| {
            this.query = filter.read(cx).value().to_string();
            cx.notify();
        });
        let this = Self {
            section,
            filter,
            query: String::new(),
            rest: cx.focus_handle(),
            _subscription: subscription,
        };
        // Letters filter from the first key (§6).
        let taking = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            if let Some(help) = taking.upgrade() {
                help.update(cx, |help, cx| help.take_keyboard(window, cx));
            }
        });
        this
    }

    /// The keyboard goes to the filter, or rests on the page where there is
    /// none, so `esc` and `⌘W` are the sheet's whichever section is on show.
    fn take_keyboard(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.section.filterable() {
            self.filter
                .update(cx, |filter, cx| filter.focus(window, cx));
        } else {
            window.focus(&self.rest, cx);
        }
    }

    /// Show `section`, with its filter cleared. The filter keeps the keyboard
    /// it took when the sheet opened: clicking a section does not move it.
    pub fn show(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.section = section;
        if !self.query.is_empty() {
            self.set_filter("", window, cx);
        }
        self.take_keyboard(window, cx);
        cx.notify();
    }

    /// `esc`: clear the filter, then close the sheet (§6.2).
    pub(in crate::views) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.query.is_empty() {
            self.close(cx);
        } else {
            self.set_filter("", window, cx);
        }
    }

    /// Close the sheet: it tells the window, which takes it away. `esc`, `⌘W`,
    /// the `×` and a press on the scrim end here.
    pub(in crate::views) fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(Close);
    }

    /// The filter's text, for a test.
    #[must_use]
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Whether the filter has the keyboard, for a test.
    #[must_use]
    pub fn filter_focused(&self, window: &Window, cx: &App) -> bool {
        gpui_kit::Focusable::focus_handle(&self.filter, cx).is_focused(window)
    }

    /// The section on show, for a test.
    #[must_use]
    pub fn section(&self) -> Section {
        self.section
    }

    /// Narrow the list to `query`, as typing in the filter does.
    pub fn set_filter(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.query = query.to_string();
        self.filter
            .update(cx, |filter, cx| filter.set_value(query, window, cx));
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

impl Render for HelpSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *tokens(cx);
        let family = mono(cx);
        let section = self.section;
        let foot = section.foot();
        let list = match section {
            Section::Keys => key_rows(&self.query, &t),
            Section::Commands => command_rows(&self.query, &t),
            Section::Tools => tool_rows(cx.global::<Catalog>(), &self.query, &t, family.clone()),
            Section::About => vec![about(&t, family.clone())],
        };
        let sections = v_flex()
            .id("help-sections")
            .test_support()
            .w(px(SECTIONS_WIDTH))
            .flex_none()
            .h_full()
            .py(px(10.))
            .bg(t.sunk)
            .border_r_1()
            .border_color(t.line)
            .children(Section::ALL.into_iter().enumerate().map(|(at, item)| {
                let current = item == section;
                h_flex()
                    .id(("help-section", at))
                    .test_support()
                    .px(px(20.))
                    .py(px(7.))
                    .cursor_pointer()
                    .text_color(if current { t.text } else { t.muted })
                    .border_l_2()
                    .border_color(if current { t.accent } else { t.clear() })
                    .when(current, |item| item.bg(t.raised))
                    .child(item.name())
                    .on_click(cx.listener(move |help, _, window, cx| help.show(item, window, cx)))
            }));
        let panel = v_flex()
            .id("help-panel")
            .test_support()
            .when(!section.filterable(), |panel| panel.track_focus(&self.rest))
            .flex_1()
            .min_w_0()
            .h_full()
            .when(section.filterable(), |panel| {
                panel.child(
                    h_flex()
                        .id("help-filter")
                        .test_support()
                        .items_center()
                        .gap(px(10.))
                        .px(px(28.))
                        .pt(px(16.))
                        .pb(px(12.))
                        .font_family(family)
                        .text_size(px(12.5))
                        .child(div().text_color(t.hint).child("filter"))
                        .child(
                            div()
                                .flex_1()
                                .child(Input::new(&self.filter).appearance(false).bordered(false)),
                        ),
                )
            })
            .child(
                div()
                    .id("help-list")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(28.))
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
