//! The tray (`app.md` §7): inside the composer's box under the text and a
//! `line` rule, the facts of the TUI's status line on the left — the mode as
//! its icon and word in its token, the provider and the model with a rule
//! between, the reasoning behind its brain icon, the profile — and on the
//! right the meter with its figure and `Commands`. Every fact is live
//! (`Facts`) and a press opens its popover
//! (§9.12). The transient words (`press esc again to clear`, `enter queues
//! while the turn runs`) take the left side for the moment they apply.

use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, TestSupportExt as _, Window,
};

use super::composer::{FactBounds, Which};
use super::Workspace;
use crate::icons::{self, Chrome, Glyph, Page};
use crate::keymap::Act;
use crate::palette::Scope;
use crate::sections::Section;
use crate::theme::{tokens, Slot, Tokens, Type as _};

/// The centre column under this width drops the profile from the tray, and
/// under [`NARROW`] shortens the model to its first word (§7).
const COMPACT: f32 = 760.;
const NARROW: f32 = 620.;

pub(super) fn render(
    ws: &Workspace,
    window: &Window,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let t = *tokens(cx);
    let facts = &ws.facts;
    // The centre column: the window less the sidebar, or the rail, or nothing.
    let centre = window.viewport_size().width.as_f32() - ws.sidebar_width();
    let open = ws.composer.open_kind();

    let left: AnyElement = match ws.composer.transient(ws, cx) {
        Some(words) => div()
            .id("transient")
            .test_support()
            .px(px(6.))
            .text_color(t.muted)
            .child(words)
            .into_any_element(),
        None => facts_row(ws, &t, centre, open, cx),
    };

    let near_full = facts.near_full();
    // The pill: the ring and the percent. The pointer on it brings up its
    // card (`views::meter`), which hangs from where it was drawn; a press
    // opens the inspector.
    let bounds = ws.composer.fact_bounds.clone();
    let meter = h_flex()
        .id("meter")
        .test_support()
        .relative()
        .flex_none()
        .gap(px(6.))
        .px(px(6.))
        .py(px(3.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|style| style.bg(t.raised))
        .when(ws.inspector_open() || ws.meter_card_open(), |meter| {
            meter.bg(t.raised)
        })
        .on_hover(cx.listener(|ws, hovered: &bool, _, cx| {
            if ws.composer.meter_hovered != *hovered {
                ws.composer.meter_hovered = *hovered;
                cx.notify();
            }
        }))
        .on_click(cx.listener(|ws, _, window, cx| ws.open_inspector(window, cx)))
        .child(
            gpui_kit::canvas(
                move |drawn, _, _| {
                    bounds.borrow_mut().insert("meter", drawn);
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .child(icons::meter(&t, facts.fraction(), near_full))
        .when_some(facts.percent(), |meter, percent| {
            meter.child(
                div()
                    .text_color(if near_full { t.warn } else { t.muted })
                    .child(format!("{percent}%")),
            )
        });

    h_flex()
        .id("tray")
        .test_support()
        .h(px(34.))
        .px(px(8.))
        .gap(px(8.))
        .slot(Slot::Ui, &t)
        .child(h_flex().flex_1().min_w_0().overflow_hidden().child(left))
        .child(meter)
        .child(div().text_color(t.hint).child("·"))
        .child(
            // `Commands`, the one visible way in (§6): a button. Its key is
            // the palette's and Help's to tell, never the button's.
            h_flex()
                .id("fact-commands")
                .test_support()
                .gap(px(4.))
                .px(px(6.))
                .py(px(3.))
                .rounded(px(4.))
                .text_color(t.hint)
                .cursor_pointer()
                .hover(|style| style.bg(t.raised))
                .child(Act::Palette.name())
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(
                        "Commands, settings, skills, sessions",
                    )
                    .build(window, cx)
                })
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.open_palette(Scope::Everything, window, cx);
                })),
        )
}

/// The facts on the left, each a button that opens its popover: the mode,
/// then the provider and the model with a rule between them, each with the
/// chevron of a menu, then the reasoning behind its brain icon and the
/// profile. A provider that does not work is `err` with the alert icon, and
/// its tooltip says why.
fn facts_row(
    ws: &Workspace,
    t: &Tokens,
    centre: f32,
    open: Option<Which>,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let facts = &ws.facts;
    let mode = facts.mode();
    let mode_glyph = Glyph::Mode(mode);
    let mode_colour = mode_glyph.paint(t);
    let model = {
        let model = facts.model();
        if centre < NARROW {
            model
                .split(['-', ':', '/'])
                .next()
                .unwrap_or("")
                .to_string()
        } else {
            model
        }
    };
    let reasoning = facts.reasoning_brief();
    let bounds = ws.composer.fact_bounds.clone();
    let chevron = || Glyph::Unfolded.icon(t).into_any_element();

    let mut items: Vec<AnyElement> = vec![fact("fact-mode", Which::Mode, open, &bounds, t, cx)
        .text_color(mode_colour)
        .gap(px(5.))
        .tooltip(|window, cx| {
            gpui_kit::component::tooltip::Tooltip::new("Cycle mode").build(window, cx)
        })
        .child(mode_glyph.icon(t))
        .child(mode.title())
        .into_any_element()];
    match facts.provider().cloned() {
        Some(provider) => {
            let problem = facts.provider_problem(&provider);
            let failing = problem.is_some();
            items.push(
                fact("fact-provider", Which::Provider, open, &bounds, t, cx)
                    .gap(px(4.))
                    .text_color(if failing { t.err } else { t.text })
                    .when_some(problem, |el, why| {
                        el.tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(why.clone())
                                .build(window, cx)
                        })
                    })
                    .child(provider.as_str().to_string())
                    .when(failing, |el| {
                        el.child(
                            div()
                                .id("fact-provider-alert")
                                .test_support()
                                .flex()
                                .child(Glyph::Faulty.icon(t)),
                        )
                    })
                    .child(chevron())
                    .into_any_element(),
            );
            items.push(
                div()
                    .id("fact-divider")
                    .test_support()
                    .flex_none()
                    .w(px(1.))
                    .h(px(16.))
                    .mx(px(2.))
                    .bg(t.hint)
                    .into_any_element(),
            );
        }
        None => {
            bounds.borrow_mut().remove("fact-provider");
        }
    }
    items.push(
        fact("fact-model", Which::Model, open, &bounds, t, cx)
            .gap(px(4.))
            .text_color(t.text)
            .child(div().min_w_0().truncate().child(model))
            .child(chevron())
            .into_any_element(),
    );
    // A fact the tray does not draw now has no place for a menu to hang from.
    if reasoning.is_empty() {
        bounds.borrow_mut().remove("fact-reasoning");
    }
    if centre < COMPACT {
        bounds.borrow_mut().remove("fact-profile");
    }
    if !reasoning.is_empty() {
        let sentence = facts.reasoning();
        items.push(
            fact("fact-reasoning", Which::Effort, open, &bounds, t, cx)
                .gap(px(5.))
                .text_color(t.muted)
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(sentence.clone()).build(window, cx)
                })
                .child(Chrome::Effort.painted(t.muted))
                .child(reasoning)
                .into_any_element(),
        );
    }
    if centre >= COMPACT {
        // The Profiles section's icon, and what the profile reads as its tooltip.
        let profile = facts.profile();
        let profile_tip = format!(
            "Profile{}{}",
            agent::present::FACT_SEPARATOR,
            agent::choices::profile_reads(profile)
        );
        items.push(
            fact("fact-profile", Which::Profile, open, &bounds, t, cx)
                .gap(px(5.))
                .text_color(t.muted)
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(profile_tip.clone())
                        .build(window, cx)
                })
                .child(Page::Settings(Section::Profiles).painted(t.muted))
                .child(profile.title())
                .into_any_element(),
        );
    }
    h_flex()
        .gap(px(4.))
        .items_center()
        .children(items)
        .into_any_element()
}

/// One fact as a button: `raised` while its popover is open or the pointer
/// is over it. Where it is drawn is kept in `bounds`, for a menu to hang
/// from it. A press that closed its own menu does not open it again.
fn fact(
    id: &'static str,
    which: Which,
    open: Option<Which>,
    bounds: &FactBounds,
    t: &Tokens,
    cx: &mut Context<Workspace>,
) -> impl StatefulInteractiveElement + ParentElement + Styled + IntoElement {
    let pressed = open == Some(which);
    let raised = t.raised;
    let bounds = bounds.clone();
    h_flex()
        .id(id)
        .test_support()
        .relative()
        .flex_none()
        .px(px(6.))
        .py(px(3.))
        .rounded(px(4.))
        .cursor_pointer()
        .hover(move |style| style.bg(raised))
        .when(pressed, |el| el.bg(t.raised))
        .on_click(cx.listener(move |ws, _, window, cx| {
            if ws.composer.shut_by_press.take() == Some(which) {
                return;
            }
            ws.open_popover(which, window, cx);
        }))
        .child(
            gpui_kit::canvas(
                move |drawn, _, _| {
                    bounds.borrow_mut().insert(id, drawn);
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        )
}
