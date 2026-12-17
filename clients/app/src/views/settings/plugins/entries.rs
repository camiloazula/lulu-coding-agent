//! A plugin's row on the Plugins page, and the lines it opens to: what one
//! frame made for it (its key boxes, while it is open), then the row drawn
//! from that.

use agent::server_keys::KeyRow;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement as _,
    MouseButton, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};
use lulu_sdk::capabilities::plugins::sheet::{Entry, PillTone};

use super::marks::{beside, control_lead, labelled_button, line, pill_element, tile, titles};
use super::{DETAIL_INDENT, PLUGIN_GUARD_ID, PLUGIN_HOOK_ID, PLUGIN_ID, UNINSTALL_ID};
use crate::icons::Chrome;
use crate::theme::{space, TextRole, Tokens, Type as _};
use crate::views::settings::keys::KeyBoxes;
use crate::views::settings::kit::{self, ButtonPurpose, PagePart, Tone};
use crate::views::settings::SettingsSheet;

/// What one frame made for a plugin's row: whether it is open, the keys its
/// servers are owed, whether its lines show (open, or asked about removal)
/// and, while they do, the masked boxes of its keys.
pub(super) struct PluginEntryShown {
    at: usize,
    entry: Entry,
    opened: bool,
    keys: Vec<KeyRow>,
    shown: bool,
    key_boxes: Option<KeyBoxes>,
}

impl PluginEntryShown {
    /// Read what the row of `entry`, the `at`th plugin found, shows, and
    /// bring its key boxes when its lines show.
    pub(super) fn of(
        settings: &mut SettingsSheet,
        at: usize,
        entry: &Entry,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Self {
        let opened = settings.plugins.open.contains(&entry.dir);
        let keys = settings.keys_of(&entry.secrets);
        let asked = settings
            .plugins
            .removing
            .as_ref()
            .is_some_and(|removal| removal.dir == entry.dir);
        let shown = opened || asked;
        let key_boxes = shown.then(|| KeyBoxes::unlabelled(settings, &keys, window, cx));
        Self {
            at,
            entry: entry.clone(),
            opened,
            keys,
            shown,
            key_boxes,
        }
    }

    /// A plugin's row: tile, name with its state, description and switch; a
    /// click opens its lines and what can be done with it under it, the row
    /// and its lines one card.
    pub(super) fn draw(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let (at, entry, opened) = (self.at, &self.entry, self.opened);
        let switch = entry.actions.can_switch.then(|| {
            let command = entry.clone();
            kit::switch(
                ("plugin-switch", at),
                entry.on,
                &entry.name,
                tokens,
                SettingsSheet::on_switch(cx, move |settings, on, cx| {
                    settings.plugins_command(command.switch_command(on), cx);
                }),
            )
        });
        // An opened plugin lulu may remove has Uninstall beside its switch:
        // the click is the answer, so it removes at once.
        let uninstall = entry.remove_command().filter(|_| opened).map(|command| {
            labelled_button(
                (UNINSTALL_ID, at),
                Some(Chrome::Delete.painted(tokens.muted)),
                "Uninstall",
                tokens,
                cx.listener(move |settings, _, _, cx| {
                    settings.plugins_uninstall(command.clone(), cx);
                }),
            )
        });
        // A press on the switch or the button is theirs, not the row's.
        let control = h_flex()
            .flex_none()
            .items_center()
            .gap(px(space::MEDIUM))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(uninstall)
            .children(switch)
            .into_any_element();
        let dir = entry.dir.clone();
        let id: gpui_kit::ElementId = (PLUGIN_ID, at).into();
        let raised = tokens.raised;
        // A key one of its servers needs and lacks is the row's pill: beside
        // the name, where a long description cannot push it out of sight.
        let needs_key = agent::server_keys::missing_notice(&self.keys).is_some();
        let pill = entry
            .pill(needs_key)
            .map(|pill| pill_element(("plugin-pill", at), pill.text, pill.tone, tokens));
        let words = if entry.actions.can_switch {
            entry.description.clone()
        } else {
            entry.state_words()
        };
        // The switch says on and off; the name of one that is off steps back.
        let name = if entry.actions.can_switch && !entry.on {
            tokens.muted
        } else {
            tokens.text
        };
        let header = kit::reach(
            h_flex().id(id.clone()),
            &id,
            PagePart::Row,
            &entry.name,
            tokens,
        )
        .test_support()
        .items_center()
        .gap(px(space::MEDIUM))
        .px(px(space::MEDIUM))
        .py(px(space::SMALL))
        .rounded(px(10.))
        .cursor_pointer()
        .hover(move |row| row.bg(raised))
        .aria_label(entry.name.clone())
        .aria_value(if opened { "open" } else { "closed" })
        .child(tile(&entry.name, tokens))
        .child(titles(&entry.name, name, pill, &words, tokens))
        .child(control)
        .on_click(cx.listener(move |settings, _: &ClickEvent, _, cx| {
            settings.plugins_toggle(&dir, cx);
        }));
        let shown = self.shown;
        let detail = shown.then(|| self.detail(settings, tokens, cx));
        // An opened plugin has an edge; a closed one keeps the edge's room, so
        // its tile and name stay where they were. Every row stands
        // [`ROW_GAP`] off the next, opened or closed.
        v_flex()
            .rounded(px(10.))
            .map(|card| {
                if shown {
                    card.border_1().border_color(tokens.line).bg(tokens.surface)
                } else {
                    card.p(px(1.))
                }
            })
            .child(header)
            .children(detail)
            .into_any_element()
    }

    /// What a plugin's open row shows: a grid of labelled lines (how it is
    /// trusted, the keys its servers are owed, its hooks, what it runs, what
    /// it contains, its folder), what can be done with it beside the line it
    /// is about, and the removal's question while one is asked.
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    fn detail(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let (at, entry) = (self.at, &self.entry);
        let mono = crate::theme::mono(cx);
        let mut grid = v_flex()
            .id(("plugin-detail", at))
            .test_support()
            .gap(px(space::MEDIUM));

        // A plugin with no switch: why, in full. Its row says it on one line,
        // which a long reason does not fit.
        if !entry.actions.can_switch {
            let why = entry.state_words();
            grid = grid.child(line(
                "State",
                0.,
                div()
                    .id(("plugin-state", at))
                    .test_support()
                    .aria_label(why.clone())
                    .slot(TextRole::Meta, tokens)
                    .text_color(tokens.text)
                    .child(why)
                    .into_any_element(),
                tokens,
            ));
        }

        // How a project plugin loads, and the button that changes it.
        if let Some(command) = entry.trust_toggle() {
            let button = kit::button(
                ("plugin-trust", at),
                entry.trust_label(),
                ButtonPurpose::Plain,
                tokens,
                cx.listener(move |settings, _, _, cx| {
                    settings.plugins_command(command.clone(), cx);
                }),
            );
            grid = grid.child(line(
                "Trust",
                control_lead(tokens.size),
                beside(
                    kit::note(
                        ("plugin-trusted", at),
                        entry.trust_words(),
                        Tone::Text,
                        tokens,
                    ),
                    vec![button],
                    tokens,
                ),
                tokens,
            ));
        }

        // The keys its servers are owed, a masked box each.
        if let Some(boxes) = &self.key_boxes {
            for key in boxes.draw(settings, &self.keys, tokens, cx) {
                grid = grid.child(line("Key", control_lead(tokens.size), key, tokens));
            }
        }

        // The hooks and the refused entries, one line each.
        let mut hooks = Vec::new();
        for (line_at, hook) in entry.hooks.iter().enumerate() {
            hooks.push(kit::note(
                (PLUGIN_HOOK_ID, at * 100 + line_at),
                hook.words(),
                if hook.check.failed() {
                    Tone::Err
                } else {
                    Tone::Muted
                },
                tokens,
            ));
        }
        for (line_at, refused) in entry.refused.iter().enumerate() {
            hooks.push(kit::note(
                (PLUGIN_HOOK_ID, at * 100 + 50 + line_at),
                refused.words(),
                Tone::Err,
                tokens,
            ));
        }
        if !hooks.is_empty() {
            grid = grid.child(line(
                "Hooks",
                0.,
                v_flex().gap(px(2.)).children(hooks).into_any_element(),
                tokens,
            ));
        }

        // Each server it bundles: its name and how lulu guards it, then the
        // command line that starts it, in the code face, read-only.
        for (line_at, server) in entry.server_rows.iter().enumerate() {
            let n = at * 100 + line_at;
            let guard = server.guarded.then(|| {
                pill_element(
                    (PLUGIN_GUARD_ID, n),
                    "egress proxy",
                    PillTone::Quiet,
                    tokens,
                )
            });
            let name = h_flex()
                .items_center()
                .gap(px(space::SMALL))
                .child(
                    div()
                        .slot(TextRole::Meta, tokens)
                        .text_color(tokens.text)
                        .child(server.name.clone()),
                )
                .children(guard);
            let command = div()
                .id(("plugin-server", n))
                .test_support()
                .aria_label(server.starts.clone())
                .px(px(space::SMALL))
                .py(px(6.))
                .rounded(px(6.))
                .bg(tokens.sunk)
                .code(TextRole::Meta, tokens, mono.clone())
                .text_color(tokens.muted)
                .child(server.starts.clone());
            let outside = server
                .outside_words()
                .map(|words| kit::note(("plugin-outside", n), words, Tone::Muted, tokens));
            grid = grid.child(line(
                "Runs",
                0.,
                v_flex()
                    .gap(px(6.))
                    .child(name)
                    .child(command)
                    .children(outside)
                    .into_any_element(),
                tokens,
            ));
        }

        // The variables its servers name a key in, said before anything reads
        // one (and where it asks to be trusted).
        if !entry.secrets.is_empty() {
            let asked: Vec<AnyElement> = entry
                .secrets
                .iter()
                .enumerate()
                .map(|(line_at, secrets)| {
                    kit::note(
                        ("plugin-asks-for", at * 100 + line_at),
                        secrets.asks_for(),
                        Tone::Muted,
                        tokens,
                    )
                })
                .collect();
            grid = grid.child(line(
                "Asks for",
                0.,
                v_flex().gap(px(2.)).children(asked).into_any_element(),
                tokens,
            ));
        }

        // Its skills and servers by count, then what the loader found about
        // them: the reason a count or a line is missing.
        let parts = entry.parts_words();
        if !parts.is_empty() || !entry.notes.is_empty() {
            let mut contains = v_flex().gap(px(2.));
            if !parts.is_empty() {
                contains =
                    contains.child(kit::note(("plugin-parts", at), parts, Tone::Text, tokens));
            }
            for (line_at, note) in entry.notes.iter().enumerate() {
                contains = contains.child(kit::note(
                    ("plugin-finding", at * 100 + line_at),
                    note.clone(),
                    Tone::Muted,
                    tokens,
                ));
            }
            grid = grid.child(line("Contains", 0., contains.into_any_element(), tokens));
        }

        // Its folder.
        grid = grid.child(line(
            "Folder",
            0.,
            div()
                .id(("plugin-folder", at))
                .test_support()
                .aria_label(entry.folder.clone())
                .code(TextRole::Meta, tokens, mono)
                .text_color(tokens.muted)
                .child(entry.folder.clone())
                .into_any_element(),
            tokens,
        ));

        let asking = settings
            .plugins
            .removing
            .as_ref()
            .filter(|removal| removal.dir == entry.dir)
            .map(|removal| {
                let keep = removal.dir.clone();
                h_flex()
                    .gap(px(space::SMALL))
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .child(kit::note(
                        ("plugin-asking", at),
                        removal.question.clone(),
                        Tone::Err,
                        tokens,
                    ))
                    .child(kit::button(
                        ("plugin-remove-yes", at),
                        "Remove",
                        ButtonPurpose::Danger,
                        tokens,
                        cx.listener(|settings, _, _, cx| settings.confirm_plugin_removal(cx)),
                    ))
                    .child(kit::button(
                        ("plugin-remove-keep", at),
                        "Keep",
                        ButtonPurpose::Plain,
                        tokens,
                        cx.listener(move |settings, _, _, cx| {
                            if settings
                                .plugins
                                .removing
                                .as_ref()
                                .is_some_and(|removal| removal.dir == keep)
                            {
                                settings.plugins.removing = None;
                                cx.notify();
                            }
                        }),
                    ))
            });
        v_flex()
            .gap(px(space::MEDIUM))
            .pl(px(DETAIL_INDENT))
            .pr(px(space::MEDIUM))
            .pt(px(space::SMALL))
            .pb(px(space::MEDIUM))
            .child(grid)
            .children(asking)
            .into_any_element()
    }
}
