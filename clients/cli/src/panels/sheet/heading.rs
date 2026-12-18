//! A sheet's heading: its title row, with the scope its changes go to, and
//! its tab row.

use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

use super::row_cells::spread;
use crate::glyph::Glyph;
use crate::keymap::{hint_spans, Binding};
use crate::theme::theme;
use crate::ui_text::display_width;

/// Between tabs.
const TAB_GAP: &str = "   ";

/// Where a sheet's changes go, stated on its title row (§8).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    /// The user-global config file.
    Saved,
    /// The user-global config file, with the secrets it points at kept in the
    /// OS keyring (the sheets that list or edit providers).
    SavedWithKeys,
    /// The saved sessions (`StorageDirs::sessions` under `lulu_home`).
    Sessions,
    /// Nothing: the sheet shows what is, or runs a command (§10's
    /// read-only sheets).
    ReadOnly,
    /// What a picker lists from: the file picker's workspace (§9.14).
    Folder(String),
    /// No words beside the title: the `/` palette (§9.13), titled after
    /// the group it lists first.
    Unnamed,
}

impl Scope {
    /// The words on a title row. `home` is the Lulu home as the UI names it
    /// (`~/.lulu` by default, else wherever it was put).
    pub(crate) fn words(&self, home: &str) -> String {
        match self {
            Scope::Saved => agent::present::saved_scope(home, false),
            Scope::SavedWithKeys => agent::present::saved_scope(home, true),
            Scope::Sessions => format!("saved in {home}/sessions"),
            Scope::ReadOnly => "read-only".to_string(),
            Scope::Folder(folder) => format!("in {folder}"),
            Scope::Unnamed => String::new(),
        }
    }
}

/// A sheet's title row and tab row: its title and the scope its changes go
/// to, the trail of sheets it sits under, and its tabs.
pub(super) struct Heading {
    pub(super) title: String,
    pub(super) scope: Scope,
    /// The Lulu home as scope words name it (`~/.lulu` by default).
    pub(super) home: String,
    /// The tab named in the trail instead of the one the sheet sits on (a
    /// provider's form opened from the Model tab is still `Providers`).
    pub(super) trail_tab: Option<String>,
    /// Further sheets this one sits under, below the settings sheet's own
    /// `Settings › <tab>` (a provider's name above its engine picker).
    pub(super) beneath: Vec<String>,
    /// The titles of the sheets this one sits under (`Settings`, a tab),
    /// drawn before its own title as a trail.
    pub(super) trail: Vec<String>,
    pub(super) tabs: Vec<String>,
    pub(super) tab: usize,
    /// No title row (nor the gap under it): the palette (§9.13).
    pub(super) untitled: bool,
}

impl Heading {
    /// `Title   scope` on the left, `key action` on the right; short of
    /// room the key goes, then the scope.
    pub(super) fn title_line(&self, key: Option<Binding>, width: usize) -> Line<'static> {
        let theme = theme();
        let bold = Style::default().fg(theme.text).add_modifier(Modifier::BOLD);
        // A sub-screen's trail: the first sheet's title in bold, the rest
        // and the arrows in `hint`, then this sheet's title in bold.
        let mut title = Vec::new();
        for (at, above) in self.trail.iter().enumerate() {
            title.push(if at == 0 {
                Span::styled(above.clone(), bold)
            } else {
                Span::styled(above.clone(), Style::default().fg(theme.hint))
            });
            // §9.13 and the form mockup separate a trail with the focus
            // mark's symbol: `Settings  ›  Integrations`.
            title.push(Span::styled(
                format!("  {}  ", Glyph::Focus.as_str()),
                Style::default().fg(theme.hint),
            ));
        }
        title.push(Span::styled(self.title.clone(), bold));
        let words = self.scope.words(&self.home);
        let scope: Vec<Span<'static>> = if words.is_empty() {
            Vec::new()
        } else {
            vec![Span::styled(
                format!("   {words}"),
                Style::default().fg(theme.hint),
            )]
        };
        let right: Vec<Span<'static>> = key.map(|key| hint_spans(key).to_vec()).unwrap_or_default();
        let own = vec![Span::styled(self.title.clone(), bold)];
        let with_scope = [title.clone(), scope].concat();
        for (left, right) in [
            (with_scope.clone(), right),
            (with_scope, Vec::new()),
            (title, Vec::new()),
        ] {
            if let Some(line) = spread(left, right, width) {
                return line;
            }
        }
        // Short of room the trail goes too.
        Line::from(own)
    }

    /// The tab names apart; the active one in accent, bold and underlined
    /// (the one underline §4 allows). Too narrow for every tab (§7), the row
    /// shows the tabs around the active one, and `…` where others are left
    /// out.
    pub(super) fn tabs_line(&self, width: usize) -> Line<'static> {
        let theme = theme();
        let (first, last) = self.shown_tabs(width);
        let mut spans = Vec::new();
        if first > 0 {
            spans.push(Span::styled(
                format!("…{TAB_GAP}"),
                Style::default().fg(theme.hint),
            ));
        }
        for (at, tab) in self.tabs.iter().enumerate().take(last + 1).skip(first) {
            if at > first {
                spans.push(Span::raw(TAB_GAP));
            }
            let style = if at == self.tab {
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else {
                Style::default().fg(theme.muted)
            };
            spans.push(Span::styled(tab.clone(), style));
        }
        if last + 1 < self.tabs.len() {
            spans.push(Span::styled(
                format!("{TAB_GAP}…"),
                Style::default().fg(theme.hint),
            ));
        }
        Line::from(spans)
    }

    /// The first and last tab the tab row shows in `width` cells: every tab
    /// when they fit, else the active one and as many of its neighbours as
    /// fit beside the `…` marks, one to the right, then one to the left.
    fn shown_tabs(&self, width: usize) -> (usize, usize) {
        let count = self.tabs.len();
        let active = self.tab.min(count.saturating_sub(1));
        let gap = display_width(TAB_GAP);
        let cells = |first: usize, last: usize| {
            let names: usize = self.tabs[first..=last]
                .iter()
                .map(|tab| display_width(tab))
                .sum();
            let marks = usize::from(first > 0) + usize::from(last + 1 < count);
            names + (last - first) * gap + marks * (1 + gap)
        };
        if count == 0 || cells(0, count - 1) <= width {
            return (0, count.saturating_sub(1));
        }
        let (mut first, mut last) = (active, active);
        loop {
            let mut grew = false;
            if last + 1 < count && cells(first, last + 1) <= width {
                last += 1;
                grew = true;
            }
            if first > 0 && cells(first - 1, last) <= width {
                first -= 1;
                grew = true;
            }
            if !grew {
                return (first, last);
            }
        }
    }
}
