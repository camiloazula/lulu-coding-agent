//! The Plugins page as one frame shows it: what the frame made (the list
//! of plugins found, the open panel's box, each plugin row's boxes), then
//! the header, the panels, the lists and the registry's rows drawn from that.

use std::rc::Rc;

use gpui_kit::component::input::InputState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    anchored, deferred, div, point, px, Anchor, AnyElement, BoxShadow, Context, Entity,
    InteractiveElement as _, IntoElement as _, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window,
};
use lulu_sdk::capabilities::plugins::ops::Command;
use lulu_sdk::capabilities::plugins::registry;
use lulu_sdk::capabilities::plugins::sheet::{self, AvailableRow, PillTone};
use lulu_sdk::capabilities::plugins::Scope;

use super::entries::PluginEntryShown;
use super::marks::{
    labelled_button, panel, pill_element, report_lines, section_title, tile, titles, InlinePanel,
};
use super::{
    FoundPlugins, Install, Panel, RegistryIndex, ADD_KEY, DETAIL_INDENT, GLOBAL, INSTALL_ID,
    NEW_KEY, OFFER_ID, PROJECT, REGISTRY, ROW_GAP, WHERE_ID,
};
use crate::icons::{Chrome, Glyph};
use crate::theme::{space, TextRole, Tokens, Type as _};
use crate::views::settings::kit::{self, ButtonPurpose, Tone};
use crate::views::settings::{SettingsSheet, TextBox};

/// The panel open under the header, with its box brought for the frame.
enum ShownPanel {
    Add(Entity<InputState>),
    New(Entity<InputState>),
    Closed,
}

/// What one frame of the Plugins page made: the plugins found, the open
/// panel's box, and each listed plugin's row, under its heading in the
/// order the page lists them.
pub(in crate::views::settings) struct PluginsShown {
    found: Rc<FoundPlugins>,
    panel: ShownPanel,
    groups: Vec<(&'static str, Vec<PluginEntryShown>)>,
}

impl PluginsShown {
    /// Read the plugins (again, when they went stale), bring the open
    /// panel's box, then each listed plugin's row: Project, then Global.
    pub(in crate::views::settings) fn of(
        settings: &mut SettingsSheet,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Self {
        let found = settings.plugins_found(cx);
        let panel = match settings.plugins.panel {
            Panel::Add => ShownPanel::Add(settings.field(
                TextBox {
                    id: ADD_KEY,
                    value: "",
                    placeholder: "A name from the registry, a folder, or a git address",
                    masked: false,
                },
                window,
                cx,
            )),
            Panel::New => ShownPanel::New(settings.field(
                TextBox {
                    id: NEW_KEY,
                    value: "",
                    placeholder: "my-plugin",
                    masked: false,
                },
                window,
                cx,
            )),
            Panel::Closed => ShownPanel::Closed,
        };
        let mut groups = Vec::new();
        for (heading, scope) in [(PROJECT, Scope::Project), (GLOBAL, Scope::Global)] {
            let mut entries = Vec::new();
            for (at, entry) in found
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.scope == scope)
            {
                entries.push(PluginEntryShown::of(settings, at, entry, window, cx));
            }
            groups.push((heading, entries));
        }
        Self {
            found,
            panel,
            groups,
        }
    }

    /// The page: the header, the open panel or the last report, the plugins
    /// found under their headings, what the registry offers, and the notes.
    pub(in crate::views::settings) fn draw(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let header = self.header(settings, tokens, cx);
        let mut body = Vec::new();
        match &self.panel {
            ShownPanel::Add(input) => body.push(self.add_panel(settings, input, tokens, cx)),
            ShownPanel::New(input) => body.push(self.new_panel(settings, input, tokens, cx)),
            ShownPanel::Closed => {
                if let Some(report) = settings.plugins.report.clone() {
                    body.push(report_lines(&report, tokens));
                }
            }
        }

        if self.found.entries.is_empty() {
            body.push(kit::note("plugins-none", sheet::EMPTY, Tone::Hint, tokens));
        }
        for (heading, entries) in &self.groups {
            let listed: Vec<AnyElement> = entries
                .iter()
                .map(|entry| entry.draw(settings, tokens, cx))
                .collect();
            if listed.is_empty() {
                continue;
            }
            body.push(section_title(heading, None, tokens));
            body.push(
                v_flex()
                    .gap(px(ROW_GAP))
                    .children(listed)
                    .into_any_element(),
            );
        }

        body.push(section_title(
            REGISTRY,
            Some(registry::label(&settings.registry_url())),
            tokens,
        ));
        body.extend(self.registry_rows(settings, tokens, cx));
        body.push(kit::note(
            "plugins-trust-note",
            sheet::NOTE,
            Tone::Hint,
            tokens,
        ));
        body.push(kit::note(
            "plugins-note",
            "Changes apply from the next turn.",
            Tone::Hint,
            tokens,
        ));
        kit::page_with(&settings.scroll, "plugins", header, body)
    }

    /// The title, **Refresh**, and the **Add plugin** split button with its
    /// menu.
    fn header(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let refresh = labelled_button(
            "plugins-refresh",
            Some(Chrome::Refresh.painted(tokens.muted)),
            "Refresh",
            tokens,
            cx.listener(|settings, _, _, cx| settings.plugins_command(Command::Reload, cx)),
        );
        let hover = tokens.on_accent_hover();
        let face = h_flex()
            .id("plugins-add")
            .test_support()
            .items_center()
            .gap(px(6.))
            .h_full()
            .pl(px(12.))
            .pr(px(10.))
            .cursor_pointer()
            .hover(move |face| face.bg(hover))
            .aria_label("Add plugin")
            .child(Chrome::Add.painted(tokens.bg))
            .child("Add plugin")
            .on_click(cx.listener(|settings, _, _, cx| {
                settings.plugins.menu = false;
                let panel = if settings.plugins.panel == Panel::Add {
                    Panel::Closed
                } else {
                    Panel::Add
                };
                settings.plugins.open_panel(panel);
                cx.notify();
            }));
        let sensed = Rc::clone(&settings.plugins.chevron);
        let chevron = h_flex()
            .id("plugins-add-menu")
            .test_support()
            .relative()
            .items_center()
            .h_full()
            .px(px(8.))
            .cursor_pointer()
            .hover(move |face| face.bg(hover))
            .aria_label("More ways to add a plugin")
            .child(Glyph::Unfolded.icon(tokens).text_color(tokens.bg))
            .child(
                gpui_kit::canvas(move |at, _, _| sensed.set(Some(at)), |_, (), _, _| {})
                    .absolute()
                    .size_full(),
            )
            .on_click(cx.listener(|settings, _, _, cx| {
                settings.plugins.menu = !settings.plugins.menu;
                cx.notify();
            }));
        let split = h_flex()
            .flex_none()
            .h(px(space::control(tokens.size)))
            .rounded(px(6.))
            .overflow_hidden()
            .bg(tokens.accent)
            .text_color(tokens.bg)
            .strong()
            .child(face)
            .child(div().w(px(1.)).h_full().bg(tokens.on_accent_rule()))
            .child(chevron);
        // The menu hangs from the split button's bottom right corner, so it
        // opens leftwards, inside the page's margin.
        let menu = settings.plugins.menu.then(|| {
            div()
                .absolute()
                .top_full()
                .right_0()
                .child(self.add_menu(tokens, cx))
        });
        // Clear of the sheet's close button in the corner.
        h_flex()
            .items_center()
            .justify_between()
            .gap(px(space::MEDIUM))
            .pr(px(space::XL))
            .child(kit::title("Plugins", tokens))
            .child(
                h_flex()
                    .items_center()
                    .gap(px(space::SMALL))
                    .child(refresh)
                    .child(div().relative().child(split).children(menu)),
            )
            .into_any_element()
    }

    /// The chevron's menu, under the split button, right edges aligned.
    fn add_menu(&self, tokens: &Tokens, cx: &mut Context<SettingsSheet>) -> AnyElement {
        let raised = tokens.raised;
        let item = |id: &'static str, label: &'static str| {
            h_flex()
                .id(id)
                .test_support()
                .items_center()
                .h(px(space::row(tokens.size)))
                .px(px(10.))
                .rounded(px(4.))
                .cursor_pointer()
                .hover(move |item| item.bg(raised))
                .aria_label(label)
                .text_color(tokens.text)
                .child(label)
        };
        let menu = v_flex()
            .id("plugins-menu")
            .test_support()
            .min_w(px(190.))
            .p(px(space::XS))
            .rounded(px(8.))
            .border_1()
            .border_color(tokens.line)
            .bg(tokens.surface)
            .shadow(vec![BoxShadow {
                color: tokens.shadow,
                offset: point(px(0.), px(10.)),
                blur_radius: px(30.),
                spread_radius: px(0.),
                inset: false,
            }])
            .occlude()
            .slot(TextRole::Ui, tokens)
            .child(item("plugins-new", "New plugin…").on_click(cx.listener(
                |settings, _, _, cx| {
                    settings.plugins.menu = false;
                    settings.plugins.open_panel(Panel::New);
                    cx.notify();
                },
            )))
            .child(
                item("plugins-open-folder", "Open plugins folder").on_click(cx.listener(
                    |settings, _, _, cx| {
                        settings.plugins.menu = false;
                        settings.plugins_open_folder(cx);
                        cx.notify();
                    },
                )),
            )
            // A press outside closes it; one on the chevron is left to the
            // chevron, whose click closes it (else it would open it again).
            .on_mouse_down_out(
                cx.listener(|settings, event: &gpui_kit::MouseDownEvent, _, cx| {
                    let on_chevron = settings
                        .plugins
                        .chevron
                        .get()
                        .is_some_and(|bounds| bounds.contains(&event.position));
                    if !on_chevron {
                        settings.plugins.menu = false;
                        cx.notify();
                    }
                }),
            );
        // Its top right corner 4 px under the split button's bottom right one.
        deferred(
            anchored()
                .anchor(Anchor::TopRight)
                .position_mode(gpui_kit::AnchoredPositionMode::Local)
                .position(point(px(0.), px(4.)))
                .child(menu),
        )
        .with_priority(1)
        .into_any_element()
    }

    /// Where the plugin goes: Global, and Project when there is a workspace.
    fn where_choices(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> Vec<AnyElement> {
        let workspace = !settings.skills_at(cx).folders.is_empty();
        let project = settings.plugins.project && workspace;
        let mut choices = vec![kit::choice(
            (WHERE_ID, 0usize),
            "Global",
            "Every project; always trusted",
            !project,
            tokens,
            cx.listener(|settings, _, _, cx| {
                settings.plugins.choose_project(false);
                cx.notify();
            }),
        )];
        if workspace {
            choices.push(kit::choice(
                (WHERE_ID, 1usize),
                "Project",
                "This project only; asks before it loads",
                project,
                tokens,
                cx.listener(|settings, _, _, cx| {
                    settings.plugins.choose_project(true);
                    cx.notify();
                }),
            ));
        }
        choices
    }

    /// The panel that installs: a text box, where it goes, **Install**, and
    /// the install's plan or report under it.
    fn add_panel(
        &self,
        settings: &SettingsSheet,
        input: &Entity<InputState>,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let busy = settings.plugins.installing.busy_words(&Install::Typed);
        // A plan shown brings its own Install and Cancel: these two go, so no
        // two buttons of the panel say Install.
        let asked = settings.plugins.installing.asks(&Install::Typed);
        let install = kit::button(
            "plugins-install",
            busy.unwrap_or("Install"),
            if busy.is_some() {
                ButtonPurpose::Plain
            } else {
                ButtonPurpose::Primary
            },
            tokens,
            cx.listener(|settings, _, _, cx| settings.plugins_install_typed(cx)),
        );
        let cancel = kit::button(
            "plugins-add-cancel",
            "Close",
            ButtonPurpose::Plain,
            tokens,
            cx.listener(|settings, _, _, cx| {
                settings.plugins.open_panel(Panel::Closed);
                cx.notify();
            }),
        );
        let report = settings
            .plugins_plan(&Install::Typed, tokens, cx)
            .or_else(|| {
                let report = settings.plugins.report.as_ref()?;
                Some(report_lines(report, tokens))
            });
        panel(
            InlinePanel {
                id: "plugins-add-panel",
                title: "Add plugin",
                field: kit::field(
                    "plugin-add-field",
                    "Plugin",
                    kit::input_box(input, "plugin-add-field", tokens),
                    None,
                    tokens,
                ),
                choices: self.where_choices(settings, tokens, cx),
                buttons: h_flex()
                    .gap(px(space::SMALL))
                    .children((!asked).then_some(install))
                    .children((!asked).then_some(cancel)),
                report,
            },
            tokens,
        )
    }

    /// The panel that makes a plugin to write: a name and where it goes.
    fn new_panel(
        &self,
        settings: &SettingsSheet,
        input: &Entity<InputState>,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let create = kit::button(
            "plugins-create",
            "Create plugin",
            ButtonPurpose::Primary,
            tokens,
            cx.listener(|settings, _, _, cx| settings.plugins_create(cx)),
        );
        let cancel = kit::button(
            "plugins-new-cancel",
            "Close",
            ButtonPurpose::Plain,
            tokens,
            cx.listener(|settings, _, _, cx| {
                settings.plugins.open_panel(Panel::Closed);
                cx.notify();
            }),
        );
        panel(
            InlinePanel {
            id: "plugins-new-panel",
            title: "New plugin",
            field: kit::field(
                "plugin-new-field",
                "Name",
                kit::input_box(input, "plugin-new-field", tokens),
                Some((
                    "Lower-case letters, digits, `-` and `.`. It opens in the list when it is made."
                        .to_string(),
                    Tone::Hint,
                )),
                tokens,
            ),
            choices: self.where_choices(settings, tokens, cx),
            buttons: h_flex().gap(px(space::SMALL)).child(create).child(cancel),
            report: None,
            },
            tokens,
        )
    }

    /// The registry's rows: what it is doing, why it failed, or the plugins it
    /// offers that are not installed.
    fn registry_rows(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> Vec<AnyElement> {
        let words = |id: &'static str, text: String, tone| vec![kit::note(id, text, tone, tokens)];
        match &settings.plugins.registry {
            RegistryIndex::Off => words(
                "plugins-registry-off",
                "The registry is not read here.".to_string(),
                Tone::Hint,
            ),
            RegistryIndex::Loading => words(
                "plugins-registry-loading",
                sheet::REGISTRY_LOADING.to_string(),
                Tone::Muted,
            ),
            RegistryIndex::Failed(why) => words(
                "plugins-registry-failed",
                sheet::registry_failed(why),
                Tone::Hint,
            ),
            RegistryIndex::Ready(index) => {
                let offered = sheet::available(&self.found.entries, index);
                if offered.is_empty() {
                    return words(
                        "plugins-registry-none",
                        sheet::REGISTRY_NOTHING_NEW.to_string(),
                        Tone::Hint,
                    );
                }
                let rows = offered
                    .iter()
                    .enumerate()
                    .map(|(at, row)| self.offer_row(settings, at, row, tokens, cx))
                    .collect::<Vec<_>>();
                // Inset by the edge an opened plugin's card has, so the tiles
                // of both lists share a column.
                vec![v_flex()
                    .gap(px(ROW_GAP))
                    .px(px(1.))
                    .children(rows)
                    .into_any_element()]
            }
        }
    }

    /// A plugin the registry offers: its tile, name and version, description
    /// and **Install**, then its install's plan while one is shown.
    fn offer_row(
        &self,
        settings: &SettingsSheet,
        at: usize,
        row: &AvailableRow,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let what = Install::Offered(row.name.clone());
        let busy = settings.plugins.installing.busy_words(&what);
        let name = row.name.clone();
        let button = kit::button(
            (INSTALL_ID, at),
            busy.unwrap_or("Install"),
            ButtonPurpose::Plain,
            tokens,
            cx.listener(move |settings, _, _, cx| settings.plugins_install_offered(&name, cx)),
        );
        let pill = row
            .version
            .as_deref()
            .map(|version| pill_element(("plugin-version", at), version, PillTone::Quiet, tokens));
        let raised = tokens.raised;
        let offer = h_flex()
            .id((OFFER_ID, at))
            .test_support()
            .items_center()
            .gap(px(space::MEDIUM))
            .px(px(space::MEDIUM))
            .py(px(space::SMALL))
            .rounded(px(10.))
            .hover(move |row| row.bg(raised))
            .aria_label(row.name.clone())
            .child(tile(&row.name, tokens))
            .child(titles(
                &row.name,
                tokens.text,
                pill,
                &row.description,
                tokens,
            ))
            .child(div().flex_none().child(button));
        // The plan starts under the plugin's name, as an opened plugin's
        // lines do.
        let plan = settings.plugins_plan(&what, tokens, cx).map(|plan| {
            div()
                .pl(px(DETAIL_INDENT))
                .pr(px(space::MEDIUM))
                .pb(px(space::SMALL))
                .child(plan)
        });
        v_flex().child(offer).children(plan).into_any_element()
    }
}
