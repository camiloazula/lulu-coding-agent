//! Settings › Editor and notifications, Appearance, and Logs and telemetry
//! (`app.md` §10): the app's own preferences, saved under `app.*` and `ui.*`
//! in the Lulu home's config through the config writer, and where the logs go
//! with the telemetry export (the SDK's `settings_fields::logs`, the words of
//! the terminal's Logs tab). A project's config can set none of the `app.*`
//! preferences (`sdk/config`'s merge drops them).

use agent::config::ThemeChoice;
use agent::settings_fields::logs;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{h_flex, IndexPath};
use gpui_kit::{
    px, AnyElement, AppContext as _, Context, Entity, IntoElement as _, ParentElement as _,
    Styled as _, Window,
};

use super::kit::{self, Kind, Tone};
use super::SettingsSheet;
use crate::authorization::{self, Authorization};
use crate::icons::Chrome;
use crate::platform::{run, Platform};
use crate::theme::Tokens;

/// The Level select's width; its menu is as wide.
const LEVEL_WIDTH: f32 = 160.;

/// The Level select's menu: the levels by name, least to most verbose; the
/// chosen one's description is under the row's name.
pub(super) type Levels = Vec<&'static str>;

/// The themes the window offers, each with what it does.
const THEMES: [(ThemeChoice, &str, &str); 3] = [
    (
        ThemeChoice::Auto,
        "auto",
        "Follow the system's light or dark",
    ),
    (ThemeChoice::Dark, "dark", "Always dark"),
    (ThemeChoice::Light, "light", "Always light"),
];

/// What the Notifications row says it does.
pub(super) const NOTIFICATIONS_DESCRIPTION: &str =
    "A finished turn or a waiting question posts a notification while the window is not in front.";

/// What the Sound row says it does.
pub(super) const SOUND_DESCRIPTION: &str = "Off unless you turn it on.";

/// What the Notifications row says about macOS, and the buttons it offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Standing {
    pub words: &'static str,
    pub tone: Tone,
    pub buttons: &'static [Button],
}

/// What the row's button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Button {
    /// Ask macOS (the permission prompt, if it has not been answered).
    Ask,
    /// Open System Settings on Lulu's notifications.
    OpenSystemSettings,
}

impl Button {
    const fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask macOS",
            Self::OpenSystemSettings => "Open System Settings…",
        }
    }

    const fn id(self) -> &'static str {
        match self {
            Self::Ask => "editor-macos-ask",
            Self::OpenSystemSettings => "editor-macos-open",
        }
    }
}

/// The row under the Notifications switch: Lulu's own switch decides first,
/// since with it off the app does not ask macOS and has nothing to say of it.
pub(super) fn standing(notifications: bool, authorization: Authorization) -> Standing {
    let (words, tone, buttons): (_, _, &[Button]) = if notifications {
        match authorization {
            Authorization::NoBundle => (
                "Notifications need the Lulu app: build it with just bundle.",
                Tone::Muted,
                &[],
            ),
            Authorization::Allowed => ("macOS allows notifications for Lulu.", Tone::Ok, &[]),
            Authorization::TurnedOff => (
                "Notifications for Lulu are turned off in macOS.",
                Tone::Err,
                &[Button::OpenSystemSettings],
            ),
            Authorization::Unknown => ("macOS has not answered yet.", Tone::Muted, &[Button::Ask]),
            Authorization::Errored => (
                "macOS has not answered yet.",
                Tone::Muted,
                &[Button::Ask, Button::OpenSystemSettings],
            ),
        }
    } else {
        ("Lulu's notifications are off.", Tone::Hint, &[])
    };
    Standing {
        words,
        tone,
        buttons,
    }
}

/// Why an editor name is refused, or the name to save (`None`: the default
/// text editor).
///
/// # Errors
///
/// A name that would be read as an option of `open`, or holds a control
/// character.
fn check_editor(text: &str) -> Result<Option<String>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if text.starts_with('-') || text.chars().any(char::is_control) {
        return Err(
            "Editor: the name of an application (Zed, Visual Studio Code) or the path of its bundle."
                .to_string(),
        );
    }
    Ok(Some(text.to_string()))
}

impl SettingsSheet {
    pub(super) fn save_app_field(&mut self, field: &str, text: &str, cx: &mut Context<Self>) {
        let saver = self.backend.saver.clone();
        match field {
            "editor" => match check_editor(text) {
                Ok(editor) => {
                    saver.change(move |cfg| cfg.app.editor.clone_from(&editor));
                    self.written(Some("Paths open in the editor you chose.".to_string()), cx);
                }
                Err(words) => self.say(Tone::Err, words, cx),
            },
            "endpoint" => {
                saver
                    .with_docs(|cfg, global, writer| logs::set_endpoint(text, cfg, global, writer));
                self.written(None, cx);
            }
            "experiment" => {
                saver.with_docs(|cfg, global, writer| {
                    logs::set_experiment_id(text, cfg, global, writer);
                });
                self.written(None, cx);
            }
            _ => {}
        }
    }

    pub(super) fn editor_page(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let app = self.backend.saver.config().app;
        let macos = standing(app.notifications(), authorization::current(cx));
        let editor = self.field(
            "a.editor",
            app.editor().unwrap_or_default(),
            Platform::current().editor_placeholder(),
            false,
            window,
            cx,
        );
        let body = vec![
            kit::note(
                "editor-note",
                "Where a path in the transcript opens, and what the system is told while the window is not in front.",
                Tone::Muted,
                t,
            ),
            kit::field(
                "editor-editor",
                "Editor",
                kit::input_box(&editor, "Editor"),
                Some((
                    Platform::current().editor_words().to_string(),
                    Tone::Hint,
                )),
                t,
            ),
            kit::rows(
                vec![
                    kit::row(
                        "editor-notifications",
                        "Notifications",
                        kit::switch(
                            "editor-notifications-switch",
                            app.notifications(),
                            "Notifications",
                            t,
                            SettingsSheet::on_switch(cx, |settings, on, cx| {
                                settings.backend.saver.change(move |cfg| cfg.app.notifications = Some(on));
                                settings.written(None, cx);
                                // Turned on, it asks macOS at once if macOS has not
                                // been asked, so the first notice is never the ask.
                                if on {
                                    authorization::refresh(cx);
                                }
                            }),
                        ),
                        Some(NOTIFICATIONS_DESCRIPTION),
                        t,
                    ),
                    kit::field(
                        "editor-macos",
                        "macOS",
                        h_flex()
                            .gap(px(10.))
                            .items_center()
                            .child(kit::note("editor-macos-words", macos.words, macos.tone, t))
                            .children(macos.buttons.iter().copied().map(|button| {
                                kit::button(button.id(), button.label(), Kind::Plain, t, move |_, _, cx| {
                                    match button {
                                        Button::Ask => authorization::refresh(cx),
                                        Button::OpenSystemSettings => authorization::open_system_settings(),
                                    }
                                })
                            })),
                        None,
                        t,
                    ),
                    kit::row(
                        "editor-sound",
                        "Sound",
                        kit::switch(
                            "editor-sound-switch",
                            app.sound(),
                            "Sound",
                            t,
                            SettingsSheet::on_switch(cx, |settings, on, cx| {
                                settings.backend.saver.change(move |cfg| cfg.app.sound = Some(on));
                                settings.written(None, cx);
                            }),
                        ),
                        Some(SOUND_DESCRIPTION),
                        t,
                    ),
                ],
                t,
            ),
        ];
        kit::page(
            &self.scroll,
            "editor",
            crate::sections::Section::Editor.name(),
            body,
        )
    }

    pub(super) fn appearance_page(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let current = self.backend.saver.config().ui.theme.unwrap_or_default();
        let mut body = vec![kit::heading("Theme", t).into_any_element()];
        for (at, (choice, word, description)) in THEMES.into_iter().enumerate() {
            body.push(kit::choice(
                ("theme", at),
                word,
                description,
                choice == current,
                t,
                cx.listener(move |settings, _, window, cx| {
                    settings
                        .backend
                        .saver
                        .change(move |cfg| cfg.ui.theme = Some(choice));
                    crate::theme::choose(choice, window.appearance(), Some(window), cx);
                    cx.refresh_windows();
                    settings.written(None, cx);
                }),
            ));
        }
        kit::page(
            &self.scroll,
            "appearance",
            crate::sections::Section::Appearance.name(),
            body,
        )
    }

    /// The Level select, made the first time the page is drawn and moved to
    /// `chosen` after, so a level set elsewhere (`/logger`, the config file)
    /// shows. Choosing a level saves it, applied at once.
    fn log_level(
        &mut self,
        levels: &[logs::LevelOption],
        chosen: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SelectState<Levels>> {
        if let Some((state, _)) = &self.log_level {
            let state = state.clone();
            if state.read(cx).selected_value() != Some(&chosen) {
                state.update(cx, |state, cx| {
                    state.set_selected_value(&chosen, window, cx);
                });
            }
            return state;
        }
        let items: Levels = levels.iter().map(|level| level.name).collect();
        let at = items.iter().position(|name| *name == chosen);
        let state = cx.new(|cx| SelectState::new(items, at.map(IndexPath::new), window, cx));
        let subscription = cx.subscribe_in(
            &state,
            window,
            |settings, _, event: &SelectEvent<Levels>, _, cx| {
                let SelectEvent::Confirm(Some(name)) = event else {
                    return;
                };
                let name = *name;
                settings.backend.saver.with_docs(|cfg, global, writer| {
                    logs::set_level(name, cfg, global, writer);
                });
                settings.written(None, cx);
            },
        );
        self.log_level = Some((state.clone(), subscription));
        state
    }

    pub(super) fn logs_page(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let config = self.backend.saver.config();
        let telemetry = logs::telemetry_fields(&config);
        let levels = logs::level_options(&config);
        let chosen = levels
            .iter()
            .find(|level| level.chosen)
            .copied()
            .unwrap_or(levels[0]);
        let level = self.log_level(&levels, chosen.name, window, cx);
        let endpoint = self.field(
            "a.endpoint",
            telemetry.endpoint.as_deref().unwrap_or_default(),
            "not set",
            false,
            window,
            cx,
        );
        let experiment = self.field(
            "a.experiment",
            telemetry.experiment_id.as_deref().unwrap_or_default(),
            "not set",
            false,
            window,
            cx,
        );
        let folder = agent::StorageDirs::lulu_home().logs();
        let shown = format!("{}/logs", self.backend.home);
        let mut body = vec![
            kit::note("logs-note", logs::NOTE, Tone::Muted, t),
            kit::rows(
                vec![
                    kit::row(
                        "logs-logging",
                        logs::LOGGING.label,
                        kit::switch(
                            "logs-logging-switch",
                            config.logger.enabled(),
                            logs::LOGGING.label,
                            t,
                            SettingsSheet::on_switch(cx, |settings, _, cx| {
                                settings.backend.saver.with_docs(|cfg, global, writer| {
                                    logs::toggle_logging(cfg, global, writer);
                                });
                                settings.written(None, cx);
                            }),
                        ),
                        Some(&logs::logging_description(&self.backend.home)),
                        t,
                    ),
                    kit::row(
                        "log-level",
                        logs::LEVEL_GROUP,
                        Select::new(&level)
                            .id("log-level-select")
                            .accessibility_label(logs::LEVEL_GROUP)
                            .w(px(LEVEL_WIDTH)),
                        Some(chosen.description),
                        t,
                    ),
                    kit::row(
                        "logs-folder",
                        "Log files",
                        kit::icon_button(
                            "logs-reveal",
                            Chrome::Folder,
                            format!("Show in {}", Platform::current().file_manager()),
                            t,
                            move |_, _, _| {
                                run(
                                    "the logs folder",
                                    &[Platform::current().show_folder(&folder)],
                                );
                            },
                        ),
                        Some(&shown),
                        t,
                    ),
                ],
                t,
            ),
        ];
        body.push(kit::heading(logs::TELEMETRY_GROUP, t).into_any_element());
        body.push(kit::note(
            "telemetry-note",
            logs::TELEMETRY_NOTE,
            Tone::Muted,
            t,
        ));
        body.push(kit::rows(
            vec![
                kit::row(
                    "telemetry-enabled",
                    logs::TELEMETRY_ENABLED.label,
                    kit::switch(
                        "telemetry-enabled-switch",
                        telemetry.enabled,
                        logs::TELEMETRY_ENABLED.label,
                        t,
                        SettingsSheet::on_switch(cx, |settings, _, cx| {
                            settings.backend.saver.with_docs(|cfg, global, writer| {
                                logs::toggle_telemetry_enabled(cfg, global, writer);
                            });
                            settings.written(None, cx);
                        }),
                    ),
                    None,
                    t,
                ),
                kit::row(
                    "telemetry-payloads",
                    logs::TELEMETRY_PAYLOADS.label,
                    kit::switch(
                        "telemetry-payloads-switch",
                        telemetry.capture_payloads,
                        logs::TELEMETRY_PAYLOADS.label,
                        t,
                        SettingsSheet::on_switch(cx, |settings, _, cx| {
                            settings.backend.saver.with_docs(|cfg, global, writer| {
                                logs::toggle_capture_payloads(cfg, global, writer);
                            });
                            settings.written(None, cx);
                        }),
                    ),
                    Some(logs::PAYLOADS_DESCRIPTION),
                    t,
                ),
            ],
            t,
        ));
        body.push(kit::field(
            "telemetry-endpoint",
            logs::TELEMETRY_ENDPOINT.label,
            kit::input_box(&endpoint, "Endpoint"),
            None,
            t,
        ));
        body.push(kit::field(
            "telemetry-experiment",
            logs::TELEMETRY_EXPERIMENT.label,
            kit::input_box(&experiment, "Experiment ID"),
            Some((logs::EXPERIMENT_NOTE.to_string(), Tone::Hint)),
            t,
        ));
        kit::page(
            &self.scroll,
            "logs",
            crate::sections::Section::Logs.name(),
            body,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_row_follows_lulus_switch_and_then_what_macos_says() {
        use Authorization::{Allowed, Errored, NoBundle, TurnedOff, Unknown};
        for authorization in [NoBundle, Allowed, TurnedOff, Unknown, Errored] {
            let off = standing(false, authorization);
            assert_eq!(off.words, "Lulu's notifications are off.");
            assert!(off.buttons.is_empty(), "off asks nothing of macOS");
        }
        let row = |authorization| standing(true, authorization);
        assert!(row(Allowed).buttons.is_empty());
        assert_eq!(row(Allowed).tone, Tone::Ok);
        assert_eq!(row(Unknown).buttons, [Button::Ask]);
        assert_eq!(row(TurnedOff).buttons, [Button::OpenSystemSettings]);
        assert_eq!(
            row(Errored).buttons,
            [Button::Ask, Button::OpenSystemSettings],
            "an error asks again and offers the pane"
        );
        let bundle = row(NoBundle);
        assert!(bundle.buttons.is_empty(), "no button outside a bundle");
        assert!(bundle.words.contains("just bundle"));
    }

    #[test]
    fn an_editor_is_a_name_or_empty_and_never_an_option() {
        assert_eq!(check_editor("  "), Ok(None));
        assert_eq!(check_editor(" Zed "), Ok(Some("Zed".to_string())));
        assert!(check_editor("-a").is_err());
        assert!(check_editor("Zed\nVim").is_err());
    }
}
