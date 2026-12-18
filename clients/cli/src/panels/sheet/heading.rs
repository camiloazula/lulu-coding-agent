//! A sheet's heading: its title row, with the scope its changes go to, and
//! its tab row.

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
