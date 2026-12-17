//! The composer's `+` and its Add menu (`app.md` §9.1, §9.12): a square
//! button at the left of the text that opens a menu over the composer, the
//! tray's menus' shape. Its rows attach files or photos from the platform's
//! chooser (`⌘U` too), mention a folder the same way (the agent reads an
//! `@folder/` as its listing), open the palette on the slash commands, and
//! open a submenu beside the menu for the skills or the plugins: a switch for
//! each one the session finds, saved as Settings saves one and the agent
//! rebuilt, then `Manage skills…` or `Manage plugins…`, which opens that page.
//!
//! The menu is the composer's popover ([`TrayFact::Add`]); the submenu rides on
//! it ([`Sub`]) and goes when it closes. `views::composer::popover` draws both. One row
//! shows the focus, nothing until a key or the pointer picks one; the
//! pointer moves it, and on its way to the submenu across the rows between,
//! the submenu stays ([`SessionView::add_pointer`]).

use std::collections::HashMap;
use std::path::PathBuf;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::Focusable as _;
use gpui_kit::{
    div, px, Bounds, Context, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, PathPromptOptions, Pixels, Point, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};
use lulu_sdk::capabilities::plugins::{self as plugins, session_skill_roots};

use super::popover;
use super::{FactBounds, TrayFact};
use crate::icons::Chrome;
use crate::keymap::KeyName;
use crate::platform::{Choose, Choosers};
use crate::popover_rows::{Answer, PopoverRowKind, PopoverSheet};
use crate::theme::Tokens;
use crate::tray_popovers;
use crate::views::{settings, SessionView};

/// Where the `+` is drawn, in the composer's fact bounds.
pub(in crate::views) const BUTTON: &str = "composer-add";
/// Where the composer's box is drawn: the menu opens over it, not over the
/// `+` inside it, so it never covers the box's edge.
pub(in crate::views) const COMPOSER_BOX: &str = "composer-box";
/// Where the submenu is drawn: a press there is not a press outside the menu.
pub(in crate::views) const SUBMENU: &str = "add-submenu";
/// The `+`'s side, the send button's.
const SIZE: f32 = 30.;
/// How far past the submenu's edges the way to it reaches, so a pointer
/// grazing its corner still counts as heading for it.
const AIM_SLACK: f32 = 6.;

/// A switch's change to the config, whichever capability made it.
type ConfigChange = Box<dyn Fn(&mut agent::Config)>;

/// What a switch in a submenu came to: a change to save, the capability's
/// refusal in its words (said in the tray unless empty), or nothing.
enum Switched {
    Save(ConfigChange),
    Refused(String),
    Nothing,
}

/// What the Add menu opens beside itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Submenu {
    Skills,
    Plugins,
}

impl Submenu {
    /// The Add menu's row that opens it.
    #[must_use]
    pub const fn row(self) -> &'static str {
        match self {
            Self::Skills => tray_popovers::ADD_SKILLS,
            Self::Plugins => tray_popovers::ADD_PLUGINS,
        }
    }

    /// The submenu a row of the Add menu opens, if it opens one.
    #[must_use]
    pub fn of_row(id: &str) -> Option<Self> {
        [Self::Skills, Self::Plugins]
            .into_iter()
            .find(|submenu| submenu.row() == id)
    }

    /// The submenu's element, for a test to find.
    #[must_use]
    pub const fn element(self) -> &'static str {
        match self {
            Self::Skills => "skills-menu",
            Self::Plugins => "plugins-menu",
        }
    }

    /// What its rows' elements are named after.
    #[must_use]
    pub const fn row_prefix(self) -> &'static str {
        match self {
            Self::Skills => "skills-row",
            Self::Plugins => "plugins-row",
        }
    }
}

/// The Add menu's rows, each drawn under its own id in the fact bounds: the
/// pointer finds its row by them.
pub(in crate::views) const ROWS: [&str; 5] = [
    tray_popovers::ADD_FILES,
    tray_popovers::ADD_FOLDER,
    tray_popovers::ADD_COMMANDS,
    tray_popovers::ADD_SKILLS,
    tray_popovers::ADD_PLUGINS,
];

/// A submenu that is open: which, its rows, its keyboard and what each switch
/// turns on or off.
pub(in crate::views) struct Sub {
    pub(in crate::views) kind: Submenu,
    pub(in crate::views) sheet: PopoverSheet,
    pub(in crate::views) focus: FocusHandle,
    pub(in crate::views) scroll: ScrollHandle,
    /// Each switch row's skill or plugin, by the row's id.
    names: HashMap<String, String>,
    /// Where the pointer last was on the row that opened it: the corner of
    /// the way to it that keeps it open while the pointer crosses the rows
    /// between.
    aim: Option<Point<Pixels>>,
}

impl SessionView {
    /// The Add menu is up.
    #[must_use]
    pub fn add_menu_open(&self) -> bool {
        self.composer.open_kind() == Some(TrayFact::Add)
    }

    /// The Add menu's submenu that is up, and whether it has the keyboard.
    #[must_use]
    pub fn add_submenu(&self, window: &Window) -> Option<(Submenu, bool)> {
        let sub = self.composer.open.as_ref()?.sub.as_ref()?;
        Some((sub.kind, sub.focus.is_focused(window)))
    }

    /// The row of the Add menu, or of its submenu, that shows the focus.
    #[must_use]
    pub fn add_menu_focus(&self) -> (Option<String>, Option<String>) {
        let Some(open) = self.composer.open.as_ref().filter(|_| self.add_menu_open()) else {
            return (None, None);
        };
        let menu = open.sheet.shown_focus().map(|row| row.id.clone());
        let sub = open
            .sub
            .as_ref()
            .and_then(|sub| sub.sheet.shown_focus())
            .map(|row| row.id.clone());
        (menu, sub)
    }

    /// The composer's text has the keyboard.
    #[must_use]
    pub fn composer_editor_focused(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        self.composer
            .editor
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
    }

    /// What the platform's chooser is up for, if it is.
    #[must_use]
    pub fn choosing(&self) -> Option<Choose> {
        self.composer.choosing
    }

    /// A row of the Add menu chosen, the menu closed: what it asks for.
    pub(in crate::views) fn add_chosen(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match id {
            tray_popovers::ADD_FILES => self.choose_attachments(Choose::Files, window, cx),
            tray_popovers::ADD_FOLDER => self.choose_attachments(Choose::Folders, window, cx),
            tray_popovers::ADD_COMMANDS => self.open_slash(window, cx),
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
            let _ = this.update_in(cx, |session_view, window, cx| {
                session_view.chosen_attachments(paths, window, cx);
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

    /// Open `kind`'s submenu beside the Add menu's row (in place of another
    /// one); with `keyboard` it has the keys and its first row the focus
    /// (`enter`, `→`, a press), else the pointer opened it and the menu
    /// keeps them.
    pub(in crate::views) fn open_submenu(
        &mut self,
        kind: Submenu,
        keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.add_menu_open() {
            return;
        }
        let stale = self
            .composer
            .open
            .as_ref()
            .is_some_and(|open| open.sub.as_ref().is_none_or(|sub| sub.kind != kind));
        let read = stale.then(|| self.submenu_sheet(kind));
        let focus = cx.focus_handle();
        let Some(open) = self.composer.open.as_mut() else {
            return;
        };
        open.sheet.focus_on(kind.row());
        if let Some((sheet, names)) = read {
            // The submenu it replaces may have had the keyboard (a press on
            // one of its rows): the menu takes it back, never nothing.
            if open
                .sub
                .as_ref()
                .is_some_and(|sub| sub.focus.is_focused(window))
            {
                window.focus(&open.focus, cx);
            }
            open.sub = Some(Sub {
                kind,
                sheet,
                focus,
                scroll: ScrollHandle::new(),
                names,
                aim: None,
            });
        }
        let Some(sub) = open.sub.as_mut() else {
            return;
        };
        if keyboard {
            if sub.sheet.shown_focus().is_none() {
                sub.sheet.move_focus(1);
            }
            window.focus(&sub.focus, cx);
        }
        cx.notify();
    }

    /// Close the submenu; the Add menu has the keyboard again if it had it.
    fn close_submenu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.composer.open.as_mut() else {
            return;
        };
        if let Some(sub) = open.sub.take() {
            if sub.focus.is_focused(window) {
                window.focus(&open.focus, cx);
            }
            cx.notify();
        }
    }

    /// The pointer moved over the Add menu: the row under it takes the focus
    /// (one highlight, the keys' and the pointer's), a row with a submenu
    /// opens it and another row closes it, unless the pointer is on its way
    /// to the open submenu across the rows between, inside the triangle from
    /// where it left that row to the submenu's near edge.
    pub(in crate::views) fn add_pointer(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (row, submenu) = {
            let drawn = self.composer.fact_bounds.borrow();
            let row = ROWS.into_iter().find(|id| {
                drawn
                    .get(id)
                    .is_some_and(|bounds| bounds.contains(&position))
            });
            (row, drawn.get(SUBMENU).copied())
        };
        let Some(open) = self.composer.open.as_mut() else {
            return;
        };
        if let Some(sub) = open.sub.as_mut() {
            if row == Some(sub.kind.row()) {
                sub.aim = Some(position);
                return;
            }
            let heading = sub
                .aim
                .zip(submenu)
                .is_some_and(|(apex, to)| heading_for(position, apex, to));
            if heading {
                return;
            }
        }
        let Some(row) = row else {
            return;
        };
        let settled = open
            .sheet
            .shown_focus()
            .is_some_and(|focused| focused.id == row)
            && Submenu::of_row(row)
                .is_none_or(|kind| open.sub.as_ref().is_some_and(|sub| sub.kind == kind));
        if settled {
            return;
        }
        open.sheet.focus_on(row);
        match Submenu::of_row(row) {
            Some(kind) => {
                self.open_submenu(kind, false, window, cx);
                if let Some(sub) = self
                    .composer
                    .open
                    .as_mut()
                    .and_then(|open| open.sub.as_mut())
                {
                    sub.aim = Some(position);
                }
            }
            None => self.close_submenu(window, cx),
        }
        cx.notify();
    }

    /// The pointer on a row of the submenu: it takes the focus.
    pub(in crate::views) fn submenu_pointer(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(sub) = self
            .composer
            .open
            .as_mut()
            .and_then(|open| open.sub.as_mut())
        {
            sub.sheet.focus_on(id);
            cx.notify();
        }
    }

    /// A key while the submenu has the keyboard: `←` and `esc` go back to
    /// the Add menu, the rest as in any menu.
    pub(in crate::views) fn submenu_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        if KeyName::Left.is(&event.keystroke) || KeyName::Escape.is(&event.keystroke) {
            self.close_submenu(window, cx);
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
        self.answer_submenu(answer, window, cx);
    }

    /// A press on a row of the submenu.
    pub(in crate::views) fn click_submenu_row(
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
        self.answer_submenu(answer, window, cx);
    }

    /// A switch flipped turns its skill or plugin on or off and the submenu
    /// stays; Manage… opens that Settings page.
    fn answer_submenu(&mut self, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sub) = self
            .composer
            .open
            .as_ref()
            .and_then(|open| open.sub.as_ref())
        else {
            return;
        };
        let kind = sub.kind;
        match answer {
            Answer::None => {}
            Answer::Close => self.close_submenu(window, cx),
            Answer::Follow(_) => {
                self.close_popover(window, cx);
                match kind {
                    Submenu::Skills => settings::open_skills("", cx),
                    Submenu::Plugins => settings::open_plugins("", cx),
                }
            }
            Answer::Choose { id } => {
                let Some(name) = sub.names.get(&id).cloned() else {
                    return;
                };
                let on = !matches!(
                    sub.sheet
                        .rows()
                        .iter()
                        .find(|row| row.id == id)
                        .map(|row| &row.kind),
                    Some(PopoverRowKind::Toggle { on: true })
                );
                self.switch(kind, name, on, cx);
            }
        }
    }

    /// The submenu's rows from what the session finds now, and each switch
    /// row's skill or plugin.
    fn submenu_sheet(&self, kind: Submenu) -> (PopoverSheet, HashMap<String, String>) {
        let at = self.skills_at();
        let config = self.switches_config();
        match kind {
            Submenu::Plugins => {
                let entries = plugins::sheet::entries(&config, &at.folders);
                let names = entries
                    .iter()
                    .filter(|entry| entry.actions.can_switch)
                    .map(|entry| (tray_popovers::plugin_id(&entry.dir), entry.name.clone()))
                    .collect();
                (tray_popovers::plugins(&entries), names)
            }
            Submenu::Skills => {
                let roots = session_skill_roots(&config, &at.folders);
                let entries =
                    capability_skills::sheet::entries(&config, at.profile, &at.folders, &roots);
                let names = entries
                    .iter()
                    .map(|entry| (tray_popovers::skill_id(entry), entry.skill.name.clone()))
                    .collect();
                (tray_popovers::skills(&entries), names)
            }
        }
    }

    /// The config the switches are read from and written to: the saver's,
    /// as Settings reads it, or the window's own with no agent behind it.
    fn switches_config(&self) -> agent::Config {
        self.link
            .as_ref()
            .map_or_else(|| self.facts.config().clone(), |link| link.saver.config())
    }

    /// Turn the skill or plugin `name` on or off through its capability's
    /// one flow (`/skills on|off`, `/plugins on|off`), and draw the submenu
    /// again from what it wrote. A refusal is said in the tray.
    fn switch(&mut self, kind: Submenu, name: String, on: bool, cx: &mut Context<Self>) {
        let config = self.switches_config();
        let at = self.skills_at();
        let switched = match kind {
            Submenu::Plugins => {
                let step = plugins::ops::run(
                    plugins::ops::Command::Switch { name, on },
                    &plugins::ops::Place {
                        config: &config,
                        profile: at.profile,
                        workspace_dirs: &at.folders,
                        skill_names: None,
                    },
                );
                match step {
                    plugins::ops::PluginFormNext::Save(saved) => {
                        Switched::Save(Box::new(move |cfg| {
                            saved.changes.iter().for_each(|change| change.apply(cfg));
                        }))
                    }
                    plugins::ops::PluginFormNext::Refuse(words) => Switched::Refused(words),
                    plugins::ops::PluginFormNext::Open(_)
                    | plugins::ops::PluginFormNext::Ask(_) => Switched::Nothing,
                }
            }
            Submenu::Skills => {
                let roots = session_skill_roots(&config, &at.folders);
                let step = capability_skills::ops::run(
                    capability_skills::ops::Command::Switch { name, on },
                    &capability_skills::ops::Place {
                        config: &config,
                        profile: at.profile,
                        workspace_dirs: &at.folders,
                        plugin_roots: &roots,
                    },
                );
                match step {
                    capability_skills::ops::SkillFormNext::Save(saved) => {
                        Switched::Save(Box::new(move |cfg| {
                            saved.changes.iter().for_each(|change| change.apply(cfg));
                        }))
                    }
                    capability_skills::ops::SkillFormNext::Refuse(words) => {
                        Switched::Refused(words)
                    }
                    capability_skills::ops::SkillFormNext::Open(_)
                    | capability_skills::ops::SkillFormNext::Ask(_) => Switched::Nothing,
                }
            }
        };
        match switched {
            Switched::Save(change) => self.save_switch(change, cx),
            Switched::Refused(words) if !words.is_empty() => self.say(words, cx),
            Switched::Refused(_) | Switched::Nothing => {}
        }
        let (sheet, names) = self.submenu_sheet(kind);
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

    /// Write `change` as Settings writes a switch, then rebuild the session's
    /// agent from the file (`settings::jobs::reload_agent`, the other
    /// sessions' too); the tray follows the agent's answer, and a failure is
    /// said in it. With no agent, the window's config takes it.
    fn save_switch(&mut self, change: ConfigChange, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            self.facts.change_config(|cfg| change(cfg));
            return;
        };
        link.saver.with_docs(|cfg, global, writer| {
            agent::config_writer::apply_config_change(cfg, global, writer, |doc| change(doc));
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
            let _ = this.update(cx, |session_view, cx| {
                if let Err(why) = &reloaded.flushed {
                    session_view.say(agent::present::config_not_saved(&why.to_string()), cx);
                }
                match reloaded.agent {
                    Some(Ok(model)) => {
                        session_view
                            .facts
                            .reloaded(reloaded.config, &reloaded.renames, model);
                        cx.notify();
                    }
                    Some(Err(why)) => {
                        session_view.say(format!("The agent could not use it: {why}"), cx);
                    }
                    None => {}
                }
            });
        })
        .detach();
    }
}

/// Whether `position` is on the way from `apex` (where the pointer left the
/// submenu's row) to the submenu `to`: inside the triangle of `apex` and the
/// submenu's near edge, a little past its corners.
fn heading_for(position: Point<Pixels>, apex: Point<Pixels>, to: Bounds<Pixels>) -> bool {
    let slack = px(AIM_SLACK);
    let top = gpui_kit::point(to.left(), to.top() - slack);
    let bottom = gpui_kit::point(to.left(), to.bottom() + slack);
    let side = |start: Point<Pixels>, end: Point<Pixels>, point: Point<Pixels>| {
        (end.x - start.x).as_f32() * (point.y - start.y).as_f32()
            - (end.y - start.y).as_f32() * (point.x - start.x).as_f32()
    };
    let (one, two, three) = (
        side(apex, top, position),
        side(top, bottom, position),
        side(bottom, apex, position),
    );
    let negative = one < 0. || two < 0. || three < 0.;
    let positive = one > 0. || two > 0. || three > 0.;
    !(negative && positive)
}

/// The composer's `+`: a square icon button at the left of the text, its
/// tooltip `Add files and more` while its menu is closed, `raised` under the
/// pointer and while its menu is open. A press opens the Add menu over the
/// composer; a press that closed it does not open it again.
pub(in crate::views) fn button(
    session_view: &SessionView,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> impl IntoElement {
    let open = session_view.add_menu_open();
    let raised = tokens.raised;
    let text = tokens.text;
    let bounds: FactBounds = session_view.composer.fact_bounds.clone();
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
        .text_color(if open { tokens.text } else { tokens.muted })
        .when(open, |button| button.bg(raised))
        .hover(move |button| button.bg(raised).text_color(text))
        .aria_label("Add")
        .aria_expanded(open)
        // Its tooltip would cover the menu it opened.
        .when(!open, |button| {
            button.tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new("Add files and more").build(window, cx)
            })
        })
        .on_click(cx.listener(|session_view, _, window, cx| {
            if session_view.composer.shut_by_press.take() == Some(TrayFact::Add) {
                return;
            }
            session_view.open_popover(TrayFact::Add, window, cx);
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

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{point, size, Bounds};

    /// The way to the submenu is the triangle from where the pointer left
    /// its row to the submenu's near edge: a pointer moving up and right
    /// across the rows between is on it, one moving up the menu is not.
    #[test]
    fn the_way_to_the_submenu_is_a_triangle_to_its_near_edge() {
        let submenu = Bounds::new(point(px(300.), px(100.)), size(px(200.), px(140.)));
        let apex = point(px(100.), px(225.));
        assert!(
            heading_for(point(px(200.), px(170.)), apex, submenu),
            "up and right"
        );
        assert!(
            heading_for(point(px(250.), px(230.)), apex, submenu),
            "straight right"
        );
        assert!(
            !heading_for(point(px(100.), px(160.)), apex, submenu),
            "straight up"
        );
        assert!(
            !heading_for(point(px(60.), px(225.)), apex, submenu),
            "back left"
        );
    }
}
