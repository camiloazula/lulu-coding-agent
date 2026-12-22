//! Settings › Editor and notifications, and Logs and telemetry: the app's own
//! preferences, saved under `app.*` and `ui.*` in the Lulu home's config
//! through the config writer, and where the logs go with the telemetry export
//! (the SDK's `settings_fields::logs`, the words of the terminal's Logs tab). A
//! project's config can set none of the `app.*` preferences (`sdk/config`'s
//! merge drops them).

use agent::config::schema::AppSettings;
use agent::settings_fields::logs;
use agent::Config;
use gpui_kit::component::input::InputState;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{h_flex, IndexPath};
use gpui_kit::{
    px, AnyElement, AppContext as _, Context, Entity, IntoElement as _, ParentElement as _,
    Styled as _, Subscription, Window,
};

use super::appearance::AdjustedColour;
use super::kit::{self, ButtonPurpose, Tone};
use super::{SettingsSheet, TextBox};
use crate::authorization::{self, Authorization};
use crate::icons::Chrome;
use crate::platform::{run, Platform};
use crate::theme::Tokens;

/// The Level select's width; its menu is as wide.
const LEVEL_WIDTH: f32 = 160.;

/// The Level select's menu: the levels by name, least to most verbose; the
/// chosen one's description is under the row's name.
pub(super) type Levels = Vec<&'static str>;

/// What the Editor and Logs pages keep between draws.
#[derive(Default)]
pub(super) struct AppPrefsPageState {
    /// The Logs page's Level select, once it has been drawn.
    pub(super) log_level: Option<(Entity<SelectState<Levels>>, Subscription)>,
}

/// What the Notifications row says it does.
pub(super) const NOTIFICATIONS_DESCRIPTION: &str =
    "A finished turn or a waiting question posts a notification while the window is not in front.";

/// What the Sound row says it does.
pub(super) const SOUND_DESCRIPTION: &str = "Off unless you turn it on.";

/// What the Notifications row says about macOS, and the buttons it offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct NotificationsStanding {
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
pub(super) fn standing(notifications: bool, authorization: Authorization) -> NotificationsStanding {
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
    NotificationsStanding {
        words,
        tone,
        buttons,
    }
}

/// An editor name that would be read as an option of `open`, or holds a
/// control character.
#[derive(Debug, thiserror::Error)]
#[error("Editor: the name of an application (Zed, Visual Studio Code) or the path of its bundle.")]
struct EditorRefused;

/// Why an editor name is refused, or the name to save (`None`: the default
/// text editor).
///
/// # Errors
///
/// A name that would be read as an option of `open`, or holds a control
/// character.
fn check_editor(text: &str) -> Result<Option<String>, EditorRefused> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if text.starts_with('-') || text.chars().any(char::is_control) {
        return Err(EditorRefused);
    }
    Ok(Some(text.to_string()))
}

impl SettingsSheet {
    pub(super) fn save_app_field(
        &mut self,
        field: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saver = self.backend.saver.clone();
        match field {
            "editor" => match check_editor(text) {
                Ok(editor) => {
                    saver.change(move |cfg| cfg.app.editor.clone_from(&editor));
                    self.written(Some("Paths open in the editor you chose.".to_string()), cx);
                }
                Err(refused) => self.say(Tone::Err, refused.to_string(), cx),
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
            "accent" => self.save_colour(AdjustedColour::Accent, text, window, cx),
            "background" => self.save_colour(AdjustedColour::Background, text, window, cx),
            "foreground" => self.save_colour(AdjustedColour::Foreground, text, window, cx),
            _ => {}
        }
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
        if let Some((state, _)) = &self.app_prefs.log_level {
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
        self.app_prefs.log_level = Some((state.clone(), subscription));
        state
    }
}

/// What one frame of the Editor page shows: the app's preferences, what
/// macOS says of notifications, and the Editor box.
pub(super) struct EditorShown {
    app: AppSettings,
    macos: NotificationsStanding,
    editor: Entity<InputState>,
}

impl EditorShown {
    /// What the page shows now; brings the Editor box.
    pub(super) fn of(
        settings: &mut SettingsSheet,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Self {
        let app = settings.backend.saver.config().app;
        let macos = standing(app.notifications(), authorization::current(cx));
        let editor = settings.field(
            TextBox {
                id: "a.editor",
                value: app.editor().unwrap_or_default(),
                placeholder: Platform::current().editor_placeholder(),
                masked: false,
            },
            window,
            cx,
        );
        Self { app, macos, editor }
    }

    pub(super) fn draw(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let body = vec![
            kit::note(
                "editor-note",
                "Where a path in the transcript opens, and what the system is told while the window is not in front.",
                Tone::Muted,
                tokens,
            ),
            kit::field(
                "editor-editor",
                "Editor",
                kit::input_box(&self.editor, "Editor", tokens),
                Some((
                    Platform::current().editor_words().to_string(),
                    Tone::Hint,
                )),
                tokens,
            ),
            kit::rows(
                vec![
                    kit::row(
                        "editor-notifications",
                        "Notifications",
                        kit::switch(
                            "editor-notifications-switch",
                            self.app.notifications(),
                            "Notifications",
                            tokens,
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
                        tokens,
                    ),
                    kit::field(
                        "editor-macos",
                        "macOS",
                        h_flex()
                            .gap(px(10.))
                            .items_center()
                            .child(kit::note("editor-macos-words", self.macos.words, self.macos.tone, tokens))
                            .children(self.macos.buttons.iter().copied().map(|button| {
                                kit::button(button.id(), button.label(), ButtonPurpose::Plain, tokens, move |_, _, cx| {
                                    match button {
                                        Button::Ask => authorization::refresh(cx),
                                        Button::OpenSystemSettings => authorization::open_system_settings(),
                                    }
                                })
                            })),
                        None,
                        tokens,
                    ),
                    kit::row(
                        "editor-sound",
                        "Sound",
                        kit::switch(
                            "editor-sound-switch",
                            self.app.sound(),
                            "Sound",
                            tokens,
                            SettingsSheet::on_switch(cx, |settings, on, cx| {
                                settings.backend.saver.change(move |cfg| cfg.app.sound = Some(on));
                                settings.written(None, cx);
                            }),
                        ),
                        Some(SOUND_DESCRIPTION),
                        tokens,
                    ),
                ],
                tokens,
            ),
        ];
        kit::page(
            &settings.scroll,
            "editor",
            crate::nav_sections::NavSection::Editor.name(),
            body,
            tokens,
        )
    }
}

/// What one frame of the Logs page shows: the config, its telemetry and
/// the level chosen, the Level select and the telemetry's two boxes.
pub(super) struct LogsShown {
    config: Config,
    telemetry: logs::TelemetryFields,
    chosen: logs::LevelOption,
    level: Entity<SelectState<Levels>>,
    endpoint: Entity<InputState>,
    experiment: Entity<InputState>,
}

impl LogsShown {
    /// What the page shows now; makes or moves the Level select and brings
    /// the boxes.
    pub(super) fn of(
        settings: &mut SettingsSheet,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Self {
        let config = settings.backend.saver.config();
        let telemetry = logs::telemetry_fields(&config);
        let levels = logs::level_options(&config);
        let chosen = levels
            .iter()
            .find(|level| level.chosen)
            .copied()
            .unwrap_or(levels[0]);
        let level = settings.log_level(&levels, chosen.name, window, cx);
        let endpoint = settings.field(
            TextBox {
                id: "a.endpoint",
                value: telemetry.endpoint.as_deref().unwrap_or_default(),
                placeholder: "not set",
                masked: false,
            },
            window,
            cx,
        );
        let experiment = settings.field(
            TextBox {
                id: "a.experiment",
                value: telemetry.experiment_id.as_deref().unwrap_or_default(),
                placeholder: "not set",
                masked: false,
            },
            window,
            cx,
        );
        Self {
            config,
            telemetry,
            chosen,
            level,
            endpoint,
            experiment,
        }
    }

    pub(super) fn draw(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let mut body = vec![
            kit::note("logs-note", logs::NOTE, Tone::Muted, tokens),
            self.logging(settings, tokens, cx),
        ];
        self.telemetry(&mut body, tokens, cx);
        kit::page(
            &settings.scroll,
            "logs",
            crate::nav_sections::NavSection::Logs.name(),
            body,
            tokens,
        )
    }

    /// The logging group: the switch, the level and the log files' folder.
    fn logging(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let folder = agent::StorageDirs::lulu_home().logs();
        let shown = agent::present::in_folder(&settings.backend.home, "logs");
        kit::rows(
            vec![
                kit::row(
                    "logs-logging",
                    logs::LOGGING.label,
                    kit::switch(
                        "logs-logging-switch",
                        self.config.logger.enabled(),
                        logs::LOGGING.label,
                        tokens,
                        SettingsSheet::on_switch(cx, |settings, _, cx| {
                            settings.backend.saver.with_docs(|cfg, global, writer| {
                                logs::toggle_logging(cfg, global, writer);
                            });
                            settings.written(None, cx);
                        }),
                    ),
                    Some(&logs::logging_description(&settings.backend.home)),
                    tokens,
                ),
                kit::row(
                    "log-level",
                    logs::LEVEL_GROUP,
                    Select::new(&self.level)
                        .id("log-level-select")
                        .accessibility_label(logs::LEVEL_GROUP)
                        .w(px(LEVEL_WIDTH)),
                    Some(self.chosen.description),
                    tokens,
                ),
                kit::row(
                    "logs-folder",
                    "Log files",
                    kit::icon_button(
                        "logs-reveal",
                        Chrome::Folder,
                        format!("Show in {}", Platform::current().file_manager()),
                        tokens,
                        move |_, _, _| {
                            run(
                                "the logs folder",
                                &[Platform::current().show_folder(&folder)],
                            );
                        },
                    ),
                    Some(&shown),
                    tokens,
                ),
            ],
            tokens,
        )
    }

    /// The telemetry group, after `body`'s: its heading and note, its two
    /// switches, and the endpoint's and the experiment's boxes.
    fn telemetry(
        &self,
        body: &mut Vec<AnyElement>,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) {
        body.push(kit::heading(logs::TELEMETRY_GROUP, tokens).into_any_element());
        body.push(kit::note(
            "telemetry-note",
            logs::TELEMETRY_NOTE,
            Tone::Muted,
            tokens,
        ));
        body.push(kit::rows(
            vec![
                kit::row(
                    "telemetry-enabled",
                    logs::TELEMETRY_ENABLED.label,
                    kit::switch(
                        "telemetry-enabled-switch",
                        self.telemetry.enabled,
                        logs::TELEMETRY_ENABLED.label,
                        tokens,
                        SettingsSheet::on_switch(cx, |settings, _, cx| {
                            settings.backend.saver.with_docs(|cfg, global, writer| {
                                logs::toggle_telemetry_enabled(cfg, global, writer);
                            });
                            settings.written(None, cx);
                        }),
                    ),
                    None,
                    tokens,
                ),
                kit::row(
                    "telemetry-payloads",
                    logs::TELEMETRY_PAYLOADS.label,
                    kit::switch(
                        "telemetry-payloads-switch",
                        self.telemetry.capture_payloads,
                        logs::TELEMETRY_PAYLOADS.label,
                        tokens,
                        SettingsSheet::on_switch(cx, |settings, _, cx| {
                            settings.backend.saver.with_docs(|cfg, global, writer| {
                                logs::toggle_capture_payloads(cfg, global, writer);
                            });
                            settings.written(None, cx);
                        }),
                    ),
                    Some(logs::PAYLOADS_DESCRIPTION),
                    tokens,
                ),
            ],
            tokens,
        ));
        body.push(kit::field(
            "telemetry-endpoint",
            logs::TELEMETRY_ENDPOINT.label,
            kit::input_box(&self.endpoint, "Endpoint", tokens),
            None,
            tokens,
        ));
        body.push(kit::field(
            "telemetry-experiment",
            logs::TELEMETRY_EXPERIMENT.label,
            kit::input_box(&self.experiment, "Experiment ID", tokens),
            Some((logs::EXPERIMENT_NOTE.to_string(), Tone::Hint)),
            tokens,
        ));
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
        assert_eq!(check_editor("  ").unwrap(), None);
        assert_eq!(check_editor(" Zed ").unwrap(), Some("Zed".to_string()));
        assert!(check_editor("-a").is_err());
        assert!(check_editor("Zed\nVim").is_err());
    }
}
