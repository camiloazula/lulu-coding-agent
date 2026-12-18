//! The Settings sheet's text boxes: the book that keeps them by key from
//! one draw to the next, the box a page asks for (`TextBox`), and what the
//! sheet does with a box: makes it, shows the config's value in it, saves it
//! when it is left, and gives the keyboard back when its page is gone.

use std::collections::{HashMap, HashSet};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{App, AppContext as _, Context, Entity, Subscription, Window};

use super::kit::Reach;
use super::{plugins, skills, SettingsSheet};

/// An input box, the text it last showed from the config and the placeholder
/// it shows now; a secret's box is masked, and where it was last drawn, its
/// eye included, is its reach.
pub(super) struct SettingInput {
    pub(super) state: Entity<InputState>,
    pub(super) shown: String,
    placeholder: String,
    secret: bool,
    pub(super) reach: Reach,
    _subscription: Subscription,
}

/// The sheet's text boxes, kept by key (`p.key`, `a.editor`) from one draw
/// to the next, and what the frames say of them.
#[derive(Default)]
pub(super) struct Fields {
    pub(super) inputs: HashMap<String, SettingInput>,
    /// The fields the last draw put on the page: one that has the keyboard
    /// and is not among them is gone, and the keyboard goes back to the sheet.
    pub(super) drawn: HashSet<String>,
    /// Fields to show the config's value in at the next draw, whatever they
    /// hold (a refusal puts the saved value back; a key typed is cleared).
    force: HashSet<String>,
}

impl Fields {
    /// A frame begins: no field is drawn yet.
    pub(super) fn begin_frame(&mut self) {
        self.drawn.clear();
    }

    /// The box kept under `id`, marked drawn by this frame, and whether the
    /// config's value was to be forced on it (which is taken): `None` when no
    /// box is kept under `id` yet.
    fn bring(&mut self, id: &str) -> Option<(&mut SettingInput, bool)> {
        let forced = self.force.remove(id);
        self.drawn.insert(id.to_string());
        self.inputs.get_mut(id).map(|field| (field, forced))
    }

    /// What the box `id` holds, trimmed: nothing when there is no box.
    pub(super) fn typed(&self, id: &str, cx: &App) -> String {
        self.inputs
            .get(id)
            .map(|field| field.state.read(cx).value().trim().to_string())
            .unwrap_or_default()
    }

    /// Empty the box `id`, if there is one, at the next draw.
    pub(super) fn clear(&mut self, id: &str) {
        if let Some(field) = self.inputs.get_mut(id) {
            field.shown = String::new();
            self.force.insert(id.to_string());
        }
    }
}

/// A text box a page draws: its key in the field book, the config's value
/// it shows, the words it shows when empty, and whether it is a secret's,
/// masked.
pub(super) struct TextBox<'a> {
    pub(super) id: &'a str,
    pub(super) value: &'a str,
    pub(super) placeholder: &'a str,
    pub(super) masked: bool,
}

impl SettingsSheet {
    /// The input box `id`, made the first time it is asked for, showing
    /// `value`. A box whose text is the config's last value follows the
    /// config; one being edited is left alone.
    pub(super) fn field(
        &mut self,
        text_box: TextBox<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let TextBox {
            id,
            value,
            placeholder,
            masked,
        } = text_box;
        if let Some((field, forced)) = self.fields.bring(id) {
            let typed = field.state.read(cx).value().to_string();
            if forced || (field.shown != value && typed == field.shown) {
                field.state.update(cx, |state, cx| {
                    state.set_value(value.to_string(), window, cx);
                });
                field.shown = value.to_string();
            }
            // The words a field shows when empty follow the config as it is now:
            // `saving…` while a key is written, `•••••••• set` after, and this
            // provider's state, not the first one drawn.
            if field.placeholder != placeholder {
                field.placeholder = placeholder.to_string();
                field.state.update(cx, |state, cx| {
                    state.set_placeholder(placeholder.to_string(), window, cx);
                });
            }
            return field.state.clone();
        }
        let shown_placeholder = placeholder.to_string();
        let state = cx.new(|cx| {
            let state = InputState::new(window, cx).masked(masked);
            state.placeholder(shown_placeholder)
        });
        state.update(cx, |state, cx| {
            state.set_value(value.to_string(), window, cx);
        });
        let key = id.to_string();
        let subscription = cx.subscribe_in(
            &state,
            window,
            move |this, state, event: &InputEvent, window, cx| {
                // `enter` in the Skills page's Name field creates the skill.
                if key == skills::NAME_KEY && matches!(event, InputEvent::PressEnter { .. }) {
                    this.create_named(cx);
                    return;
                }
                // `enter` in the Plugins page's Add box installs, in its New
                // box makes the plugin.
                if matches!(event, InputEvent::PressEnter { .. }) {
                    if key == plugins::ADD_KEY {
                        this.plugins_install_typed(cx);
                        return;
                    }
                    if key == plugins::NEW_KEY {
                        this.plugins_create(cx);
                        return;
                    }
                }
                if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    let text = state.read(cx).value().to_string();
                    this.leave_field(&key, text, window, cx);
                }
            },
        );
        self.fields.inputs.insert(
            id.to_string(),
            SettingInput {
                state: state.clone(),
                shown: value.to_string(),
                placeholder: placeholder.to_string(),
                secret: masked,
                reach: Reach::default(),
                _subscription: subscription,
            },
        );
        state
    }

    /// Show the config's value in every field at the next draw (another
    /// provider was chosen, a form was reset).
    pub(super) fn resync_fields(&mut self, prefix: &str) {
        for id in self.fields.inputs.keys() {
            if id.starts_with(prefix) {
                self.fields.force.insert(id.clone());
            }
        }
    }

    /// A field was left (`enter` or focus away) holding `text`: save it if
    /// it is not what it showed.
    pub(super) fn leave_field(
        &mut self,
        id: &str,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field) = self.fields.inputs.get_mut(id) else {
            return;
        };
        // What a secret's eye showed is part of the edit: leaving the box,
        // saved or not, masks it again (tui.md §6, `ctrl+r show`).
        if field.secret {
            field
                .state
                .update(cx, |state, cx| state.set_masked(true, window, cx));
        }
        if field.shown == text {
            // `Custom` was chosen and the box left as it was: the select goes
            // back to the accent in force.
            if id == "a.accent" && self.appearance.custom_left_unchanged() {
                cx.notify();
            }
            return;
        }
        // The Skills page's name is read by its Create button, and kept as
        // typed until then.
        if id.starts_with("s.") {
            return;
        }
        field.shown.clone_from(&text);
        // Whatever the save does, the field shows the config's value next.
        self.fields.force.insert(id.to_string());
        if self.refuse_while_busy(cx) {
            return;
        }
        let Some((page, rest)) = id.split_once('.') else {
            return;
        };
        match page {
            "p" => self.save_provider_field(rest, &text, cx),
            "m" => self.save_models_field(rest, &text, cx),
            "i" => self.save_integrations_field(rest, &text, window, cx),
            "a" => self.save_app_field(rest, &text, window, cx),
            _ => {}
        }
        cx.notify();
    }

    /// A field that has the keyboard and was not drawn this time (its page
    /// is gone) gives it back to the sheet, so `esc` is the sheet's.
    pub(super) fn release_gone_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let gone = self.fields.inputs.iter().any(|(id, field)| {
            !self.fields.drawn.contains(id)
                && gpui_kit::Focusable::focus_handle(&field.state, cx).is_focused(window)
        });
        if gone {
            window.focus(&self.focus, cx);
        }
    }
}

impl SettingsSheet {
    /// Where the box `id` takes its bounds as it is drawn: a secret's box
    /// ([`kit::secret_box`]), made by [`Self::field`] first.
    pub(super) fn reach_of(&self, id: &str) -> Reach {
        self.fields
            .inputs
            .get(id)
            .map(|field| field.reach.clone())
            .unwrap_or_default()
    }

    /// The input box `id` (`p.key`, `a.editor`), once a frame has drawn it; for
    /// a test that types into it.
    #[must_use]
    pub fn input_of(&self, id: &str) -> Option<Entity<InputState>> {
        self.fields.inputs.get(id).map(|field| field.state.clone())
    }
}

impl SettingsSheet {
    /// The words box `id` shows when it is empty, as the sheet last set them;
    /// for a test.
    #[must_use]
    pub fn placeholder_of(&self, id: &str) -> Option<String> {
        self.fields
            .inputs
            .get(id)
            .map(|field| field.placeholder.clone())
    }
}

/// A box the last frame drew, as a test reads it: its key, the text it holds,
/// the words it shows when empty, and whether it was made masked.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BoxDrawn {
    pub(super) id: String,
    pub(super) value: String,
    pub(super) placeholder: String,
    pub(super) masked: bool,
}

#[cfg(test)]
impl SettingsSheet {
    /// The boxes the last frame drew, by key: those of the field book whose
    /// key is among the drawn.
    pub(super) fn boxes_drawn(&self, cx: &App) -> Vec<BoxDrawn> {
        let mut boxes: Vec<BoxDrawn> = self
            .fields
            .inputs
            .iter()
            .filter(|(id, _)| self.fields.drawn.contains(*id))
            .map(|(id, field)| BoxDrawn {
                id: id.clone(),
                value: field.state.read(cx).value().to_string(),
                placeholder: field.placeholder.clone(),
                masked: field.secret,
            })
            .collect();
        boxes.sort_by(|one, other| one.id.cmp(&other.id));
        boxes
    }

    /// The keys of every box the field book holds, drawn or not, in order.
    pub(super) fn boxes_held(&self) -> Vec<String> {
        let mut held: Vec<String> = self.fields.inputs.keys().cloned().collect();
        held.sort();
        held
    }
}
