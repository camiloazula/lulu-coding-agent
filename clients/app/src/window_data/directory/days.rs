//! The By time view's day groups: the rows of every workspace in one list,
//! newest first, under the day their last activity falls in.

use std::collections::HashSet;

use chrono::{DateTime, Utc};

use super::{DirectoryEntry, SHOWN};
use crate::clock::Zone;
use crate::sessions::Age;

/// One day group of the By time view: the rows of every workspace whose last
/// activity falls in `age`, newest first, each with the workspace it is
/// listed under. The fold is per group, as a workspace's is in the other view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Day {
    pub age: Age,
    /// `(its workspace, the row)`, newest activity first.
    pub rows: Vec<(usize, DirectoryEntry)>,
    /// The fold is open: every row is shown, not the newest [`SHOWN`].
    pub all: bool,
}

impl Day {
    /// The rows drawn, in order.
    #[must_use]
    pub fn shown(&self) -> &[(usize, DirectoryEntry)] {
        if self.all {
            &self.rows
        } else {
            &self.rows[..self.rows.len().min(SHOWN)]
        }
    }

    /// How many rows are behind the fold: what `▸ N more` counts.
    #[must_use]
    pub fn hidden(&self) -> usize {
        self.rows.len() - self.shown().len()
    }

    /// Whether the group has more than it starts with.
    #[must_use]
    pub fn can_fold(&self) -> bool {
        self.rows.len() > SHOWN
    }

    /// Whether the session `id` is in the group but not drawn.
    #[must_use]
    pub fn hides(&self, id: &str) -> bool {
        self.rows[self.shown().len()..]
            .iter()
            .any(|(_, entry)| entry.id.as_deref() == Some(id))
    }
}

/// The By time view (`app.md` §7): the rows of every workspace in one list,
/// newest activity first, under the day groups of [`Age`] (a group with nothing
/// in it is left out), each row naming its workspace (`workspace`: there is no
/// header over it). A row is in the day its last activity falls in as of `now`
/// by calendar day in `zone` ([`Age::of`]), so the groups are right whenever
/// they are drawn: a session that waited since 23:50 is yesterday's at 00:10,
/// and one whose time is ahead of `now` (an open session not saved yet) is
/// today's. `groups` gives each workspace's place, name and every row;
/// `unfolded` the day groups whose fold is open. A tie keeps the order of the
/// workspaces, then of their rows. A pinned session is left out: the Pinned
/// section above the day groups draws it.
#[must_use]
pub fn by_time<'a, S: std::hash::BuildHasher>(
    groups: impl IntoIterator<Item = (usize, &'a str, &'a [DirectoryEntry])>,
    unfolded: &HashSet<Age, S>,
    now: DateTime<Utc>,
    zone: Zone,
) -> Vec<Day> {
    let mut rows: Vec<(Age, usize, DirectoryEntry)> = groups
        .into_iter()
        .flat_map(|(at, name, entries)| {
            // A pinned session is drawn in the Pinned section, not here.
            entries
                .iter()
                .filter(|entry| entry.pinned.is_none())
                .map(move |entry| {
                    // Ahead of now counts as now (and spares the zone a moment it
                    // cannot name).
                    let then = entry.at.min(now);
                    let mut row = entry.clone();
                    row.workspace = Some(name.to_string());
                    (Age::of(then, now, zone), at, row)
                })
        })
        .collect();
    rows.sort_by_key(|(_, _, entry)| std::cmp::Reverse(entry.at));
    Age::ALL
        .into_iter()
        .filter_map(|age| {
            let of_age: Vec<(usize, DirectoryEntry)> = rows
                .iter()
                .filter(|(found, _, _)| *found == age)
                .map(|(_, at, entry)| (*at, entry.clone()))
                .collect();
            (!of_age.is_empty()).then(|| Day {
                age,
                rows: of_age,
                all: unfolded.contains(&age),
            })
        })
        .collect()
}
