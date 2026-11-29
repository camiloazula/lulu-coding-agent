//! The composer's `+` and its Add menu (`app.md` §9.1, §9.12): a square
//! button at the left of the text that opens a menu over it, the tray's
//! menus' shape. Its rows attach files or photos from the platform's chooser
//! (`⌘U` too), mention a folder the same way (the agent reads an `@folder/`
//! as its listing), open the palette on the slash commands, and open the
//! Plugins submenu beside the menu: a switch for each plugin the session
//! finds, saved as Settings › Plugins saves one and the agent rebuilt, then
//! `Manage plugins…`, which opens that page.
//!
//! The menu is the composer's popover ([`Which::Add`]); the submenu rides on
//! it ([`Sub`]) and goes when it closes. `views::popover` draws both.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, Context, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, PathPromptOptions, ScrollHandle, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window,
};
use lulu_sdk::capabilities::plugins::ops::{self, Change, Command, Place, Step};
use lulu_sdk::capabilities::plugins::sheet;

use super::composer::{FactBounds, Which};
use super::{popover, settings, Workspace};
use crate::icons::Chrome;
use crate::palette::Scope;
use crate::platform::{Choose, Choosers};
use crate::popover::{Answer, Sheet};
use crate::popovers;
use crate::theme::Tokens;

/// Where the `+` is drawn, in the composer's fact bounds: the menu hangs
/// from it.
pub(super) const BUTTON: &str = "composer-add";
/// Where the Add menu's Plugins row is drawn: the submenu opens beside it.
pub(super) const PLUGINS_ROW: &str = "add-plugins-row";
/// Where the submenu is drawn: a press there is not a press outside the menu.
pub(super) const SUBMENU: &str = "add-plugins-menu";
/// The `+`'s side, the send button's.
const SIZE: f32 = 30.;

/// The Plugins submenu: its rows, its keyboard and the plugins it lists.
pub(super) struct Sub {
    pub(super) sheet: Sheet,
    pub(super) focus: FocusHandle,
    pub(super) scroll: ScrollHandle,
    /// Each switch row's plugin, by the row's id.
    names: HashMap<String, String>,
}

impl Workspace {
    /// The Add menu is up.
    #[must_use]
    pub fn add_menu_open(&self) -> bool {
        self.composer.open_kind() == Some(Which::Add)
    }

    /// The Add menu's Plugins submenu is up, and whether it has the
    /// keyboard.
    #[must_use]
    pub fn plugins_menu(&self, window: &Window) -> Option<bool> {
        let sub = self.composer.open.as_ref()?.sub.as_ref()?;
        Some(sub.focus.is_focused(window))
    }

    /// What the platform's chooser is up for, if it is.
    #[must_use]
    pub fn choosing(&self) -> Option<Choose> {
        self.composer.choosing
    }

    /// A row of the Add menu chosen, the menu closed: what it asks for.
    pub(super) fn add_chosen(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match id {
            popovers::ADD_FILES => self.choose_attachments(Choose::Files, window, cx),
            popovers::ADD_FOLDER => self.choose_attachments(Choose::Folders, window, cx),
            popovers::ADD_COMMANDS => self.open_palette(Scope::Commands, window, cx),
            _ => {}
        }
    }

    /// The platform's chooser for files (any number, attached as a drop
    /// attaches them) or folders (each an `@folder/` mention). One at a time;
    /// a test that set [`Choosers`] is handed the ask instead, and answers it
    /// with [`Self::chosen_attachments`].
    pub fn choose_attachments(
        &mut self,
        choose: Choose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.composer.choosing.is_some() {
            return;
        }
        self.close_popover_keeping_focus(cx);
        self.composer.choosing = Some(choose);
        cx.notify();
        if let Some(choosers) = cx.try_global::<Choosers>() {
            choosers.0.borrow_mut().push(choose);
            return;
        }
        let folders = choose == Choose::Folders;
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: !folders,
            directories: folders,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let paths = match chosen.await {
                Ok(Ok(Some(paths))) => paths,
                _ => Vec::new(),
            };
            let _ = this.update_in(cx, |ws, window, cx| {
                ws.chosen_attachments(paths, window, cx);
            });
        })
        .detach();
    }

    /// The chooser answered `paths` (none when it was cancelled): they go in
    /// at the caret, and the keyboard is back in the text.
    pub fn chosen_attachments(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.composer.choosing.take().is_none() {
            return;
        }
        if !paths.is_empty() {
            self.attach_paths(&paths, window, cx);
        }
        self.composer_takes_keyboard(window, cx);
        cx.notify();
    }

    /// Open the Plugins submenu beside the Add menu's row; with `keyboard`
    /// it has the keys (`enter`, `→`, a press), else the pointer opened it
    /// and the menu keeps them.
    pub(super) fn open_plugins_menu(
        &mut self,
        keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.add_menu_open() {
            return;
        }
        let read = self
            .composer
            .open
            .as_ref()
            .is_some_and(|open| open.sub.is_none())
            .then(|| self.plugins_sheet());
        let focus = cx.focus_handle();
        let Some(open) = self.composer.open.as_mut() else {
            return;
        };
        if let Some((sheet, names)) = read {
            open.sub = Some(Sub {
                sheet,
                focus,
                scroll: ScrollHandle::new(),
                names,
            });
        }
        let Some(sub) = open.sub.as_ref() else {
            return;
        };
        if keyboard {
            window.focus(&sub.focus, cx);
        }
        cx.notify();
    }

    /// Close the submenu; the Add menu has the keyboard again.
    fn close_plugins_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.composer.open.as_mut() else {
            return;
        };
        if open.sub.take().is_some() {
            window.focus(&open.focus, cx);
            cx.notify();
        }
    }

    /// The pointer on a row of the Add menu: Plugins opens its submenu,
    /// another row closes it.
    pub(super) fn hover_add_row(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if id == popovers::ADD_PLUGINS {
            self.open_plugins_menu(false, window, cx);
        } else if let Some(open) = self.composer.open.as_mut() {
            let had_keys = open
                .sub
                .take()
                .is_some_and(|sub| sub.focus.is_focused(window));
            if had_keys {
                window.focus(&open.focus, cx);
            }
            cx.notify();
        }
    }

    /// A key while the submenu has the keyboard: `←` and `esc` go back to
    /// the Add menu, the rest as in any menu.
    pub(super) fn plugins_menu_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        if matches!(event.keystroke.key.as_str(), "left" | "escape") {
            self.close_plugins_menu(window, cx);
            return;
        }
        let Some(sub) = self
            .composer
            .open
            .as_mut()
            .and_then(|open| open.sub.as_mut())
        else {
            return;
        };
        let answer = popover::answer_of(&mut sub.sheet, event);
        cx.notify();
        self.answer_plugins(answer, window, cx);
    }

    /// A press on a row of the submenu.
    pub(super) fn click_plugins_row(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sub) = self
            .composer
            .open
            .as_mut()
            .and_then(|open| open.sub.as_mut())
        else {
            return;
        };
        sub.sheet.focus_on(id);
        let answer = sub.sheet.enter();
        self.answer_plugins(answer, window, cx);
    }

    /// A switch flipped turns its plugin on or off and the submenu stays;
    /// Manage plugins… opens Settings › Plugins.
    fn answer_plugins(&mut self, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        match answer {
            Answer::None => {}
            Answer::Close => self.close_plugins_menu(window, cx),
            Answer::Follow(_) => {
                self.close_popover(window, cx);
                settings::open_plugins("", cx);
            }
            Answer::Choose { id } => {
                let Some(sub) = self
                    .composer
                    .open
                    .as_ref()
                    .and_then(|open| open.sub.as_ref())
                else {
                    return;
                };
                let Some(name) = sub.names.get(&id).cloned() else {
                    return;
                };
                let on = !matches!(
                    sub.sheet
                        .rows()
                        .iter()
                        .find(|row| row.id == id)
                        .map(|row| &row.kind),
                    Some(crate::popover::Kind::Toggle { on: true })
                );
                self.switch_plugin(name, on, cx);
            }
        }
    }

    /// The plugins the session finds, as the submenu's rows, and each switch
    /// row's plugin.
    fn plugins_sheet(&self) -> (Sheet, HashMap<String, String>) {
        let at = self.skills_at();
        let entries = sheet::entries(&self.plugins_config(), &at.folders);
        let names = entries
            .iter()
            .filter(|entry| entry.can_switch)
            .map(|entry| (popovers::plugin_id(&entry.dir), entry.name.clone()))
            .collect();
        (popovers::plugins(&entries), names)
    }

    /// The config the plugins are switched in: the saver's, as Settings ›
    /// Plugins reads it, or the window's own with no agent behind it.
    fn plugins_config(&self) -> agent::Config {
        self.link
            .as_ref()
            .map_or_else(|| self.facts.config().clone(), |link| link.saver.config())
    }

    /// Turn the plugin `name` on or off through the plugins capability's one
    /// flow (`/plugins on|off`), and draw the submenu again from what it
    /// wrote. A refusal is said in the tray.
    fn switch_plugin(&mut self, name: String, on: bool, cx: &mut Context<Self>) {
        let config = self.plugins_config();
        let at = self.skills_at();
        let step = ops::run(
            Command::Switch { name, on },
            &Place {
                config: &config,
                profile: at.profile,
                workspace_dirs: &at.folders,
                skill_names: None,
            },
        );
        match step {
            Step::Save(saved) => self.save_plugin_changes(saved.changes, cx),
            Step::Refuse(words) => self.say(words, cx),
            Step::Open(_) | Step::Ask(_) => {}
        }
        let (sheet, names) = self.plugins_sheet();
        if let Some(sub) = self
            .composer
            .open
            .as_mut()
            .and_then(|open| open.sub.as_mut())
        {
            sub.sheet.set_rows(sheet.rows().to_vec());
            sub.names = names;
        }
        cx.notify();
    }

    /// Write `changes` as Settings › Plugins writes them, then rebuild the
    /// session's agent from the file (`settings::jobs::reload_agent`, the
    /// other sessions' too); the tray follows the agent's answer, and a
    /// failure is said in it. With no agent, the window's config takes them.
    fn save_plugin_changes(&mut self, changes: Vec<Change>, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            self.facts.change_config(|cfg| {
                for change in &changes {
                    change.apply(cfg);
                }
            });
            return;
        };
        link.saver.with_docs(|cfg, global, writer| {
            agent::config_writer::apply_config_change(cfg, global, writer, |doc| {
                for change in &changes {
                    change.apply(doc);
                }
            });
        });
        let work = link.bridge.run(settings::jobs::reload_agent(
            link.saver.clone(),
            Some(link.op_tx.clone()),
            self.current.clone().unwrap_or_default(),
            Vec::new(),
        ));
        cx.spawn(async move |this, cx| {
            let Ok(reloaded) = work.await else {
                return;
            };
            let _ = this.update(cx, |ws, cx| {
                if let Err(why) = &reloaded.flushed {
                    ws.say(agent::present::config_not_saved(why), cx);
                }
                match reloaded.agent {
                    Some(Ok(model)) => {
                        ws.facts.reloaded(reloaded.config, &reloaded.renames, model);
                        cx.notify();
                    }
                    Some(Err(why)) => ws.say(format!("The agent could not use it: {why}"), cx),
                    None => {}
                }
            });
        })
        .detach();
    }
}

/// The composer's `+`: a square icon button at the left of the text, its
/// tooltip `Add files and more`, `raised` under the pointer and while its
/// menu is open. A press opens the Add menu over it; a press that closed it
/// does not open it again.
pub(super) fn button(ws: &Workspace, t: &Tokens, cx: &mut Context<Workspace>) -> impl IntoElement {
    let open = ws.add_menu_open();
    let raised = t.raised;
    let text = t.text;
    let bounds: FactBounds = ws.composer.fact_bounds.clone();
    div()
        .id(BUTTON)
        .test_support()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(SIZE))
        .rounded(px(8.))
        .cursor_pointer()
        .text_color(if open { t.text } else { t.muted })
        .when(open, |button| button.bg(raised))
        .hover(move |button| button.bg(raised).text_color(text))
        .aria_label("Add")
        .tooltip(|window, cx| {
            gpui_kit::component::tooltip::Tooltip::new("Add files and more").build(window, cx)
        })
        .on_click(cx.listener(|ws, _, window, cx| {
            if ws.composer.shut_by_press.take() == Some(Which::Add) {
                return;
            }
            ws.open_popover(Which::Add, window, cx);
        }))
        .child(
            gpui_kit::canvas(
                move |drawn, _, _| {
                    bounds.borrow_mut().insert(BUTTON, drawn);
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .child(Chrome::Add.button_icon())
}
