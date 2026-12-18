//! A session's title edited in place (`app.md` §7): in its row of the
//! sidebar or in the strip's title, saved through `/title`'s own code
//! (`agent::title`) when it ends with new words.

use std::sync::Arc;

use agent::capabilities_core::tidy_title;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AppContext as _, Context, Entity, Subscription, Window};

use crate::views::shell::Shell;

/// A title being edited in its row.
pub(in crate::views) struct Renaming {
    id: String,
    /// What the row said when the edit began: an edit that ends as it began
    /// saves nothing (so the first-message default is never frozen as a name).
    original: String,
    /// The edit is in the strip's title, not in the sidebar's row.
    in_strip: bool,
    pub(in crate::views) input: Entity<InputState>,
    /// The field has had the keyboard: losing it after that leaves the edit
    /// (before that it is only not drawn yet).
    focused: bool,
    _events: Subscription,
}

impl Renaming {
    pub(in crate::views) fn id(&self) -> &str {
        &self.id
    }

    /// Whether the field is in the strip's title.
    pub(in crate::views) const fn in_strip(&self) -> bool {
        self.in_strip
    }
}

impl Shell {
    /// Edit the title of the saved session `id` in its row: the title becomes
    /// a field, `⏎` saves it as `/title` would, `esc` leaves it as it was.
    pub fn rename_session(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_rename(id, false, window, cx);
    }

    /// [`Self::rename_session`], the field in the strip's title: asked from
    /// the strip's menu, where the sidebar's row may be hidden.
    pub fn rename_session_in_strip(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_rename(id, true, window, cx);
    }

    fn begin_rename(
        &mut self,
        id: &str,
        in_strip: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A session whose first save has landed but is not in the list yet is
        // still called what its open row says.
        let Some(title) = self.lists.title_of_saved(id).or_else(|| {
            let at = self.sessions.of_id(id, cx)?;
            Some(self.sessions.title_of(at, &self.lists, cx))
        }) else {
            return;
        };
        self.rows.renaming = None;
        if !in_strip {
            self.unfold_for(id, cx);
        }
        let original = title.clone();
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |state, cx| {
            state.set_value(title, window, cx);
            state.select_all(window, cx);
            state.focus(window, cx);
        });
        let events = cx.subscribe_in(&input, window, Self::on_rename_input);
        self.rows.renaming = Some(Renaming {
            id: id.to_string(),
            original,
            in_strip,
            input,
            focused: false,
            _events: events,
        });
        cx.notify();
    }

    fn on_rename_input(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::PressEnter { .. } => self.finish_rename(true, window, cx),
            InputEvent::Focus => {
                if let Some(renaming) = self.rows.renaming.as_mut() {
                    renaming.focused = true;
                }
            }
            InputEvent::Blur => {
                if self
                    .rows
                    .renaming
                    .as_ref()
                    .is_some_and(|renaming| renaming.focused)
                {
                    self.finish_rename(false, window, cx);
                }
            }
            InputEvent::Change => {}
        }
    }

    /// Leave the edit: save the words when `save`, and give the keyboard back
    /// to the row.
    pub fn finish_rename(&mut self, save: bool, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(renaming) = self.rows.renaming.take() else {
            return;
        };
        self.rows.focus_next = Some(renaming.id.clone());
        if save {
            let words = renaming.input.read(cx).value().to_string();
            match tidy_title(&words) {
                // As it began: nothing to save.
                Some(title) if title == renaming.original => {}
                Some(_) => self.save_title(&renaming.id, &words, cx),
                // Emptied: the session is called its first message again.
                None => self.save_title(&renaming.id, agent::present::TITLE_CLEAR_FLAG, cx),
            }
        }
        cx.notify();
    }

    /// Name the saved session `id` what `words` say, through the SDK's
    /// `/title`; the row says it at once and the lists are read again after.
    pub fn save_title(&mut self, id: &str, words: &str, cx: &mut Context<Self>) {
        // A name shows at once; taking it back shows when the list is read.
        if let Some(title) = tidy_title(words).filter(|_| {
            !words
                .trim()
                .eq_ignore_ascii_case(agent::present::TITLE_CLEAR_FLAG)
        }) {
            for group in &mut self.lists.groups {
                for row in group.saved.iter_mut().filter(|row| row.id == id) {
                    row.title.clone_from(&title);
                }
            }
        }
        cx.notify();
        let Some(env) = self.env.clone() else {
            return;
        };
        let (memory, id, words) = (Arc::clone(&env.memory), id.to_string(), words.to_string());
        let named = env
            .bridge
            .run(async move { agent::title::set(memory.as_ref(), Some(&id), &words).await });
        cx.spawn(async move |this, cx| {
            let said = named.await;
            let _ = this.update(cx, |shell, cx| {
                match said {
                    Ok(Err(why)) => shell.say(&why.to_string(), cx),
                    // Taken back: said, since no row shows a change at once.
                    Ok(Ok(said)) if said == agent::present::TITLE_CLEARED => shell.say(&said, cx),
                    _ => {}
                }
                shell.refresh_groups(cx);
            });
        })
        .detach();
    }
}
