//! Semantic versions, only as far as `lulu plugin add` needs them: is the
//! incoming `version` greater than the installed one (§10.2 of the spec).
//!
//! The order is `SemVer` 2.0.0's: the three numbers first, then a version with a
//! pre-release is lower than the same version without one, and pre-release
//! identifiers compare one by one (numbers as numbers, below words). Build
//! metadata after `+` is ignored.

use std::cmp::Ordering;

/// One identifier of a pre-release (`alpha`, `1`).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Identifier {
    Number(u64),
    Word(String),
}

impl Ord for Identifier {
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => a.cmp(b),
            (Self::Number(_), Self::Word(_)) => Ordering::Less,
            (Self::Word(_), Self::Number(_)) => Ordering::Greater,
            (Self::Word(a), Self::Word(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for Identifier {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// A parsed `MAJOR.MINOR.PATCH[-pre-release][+build]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Version {
    core: [u64; 3],
    pre: Vec<Identifier>,
}

impl Version {
    /// Read `text`, or `None` when it is not a `SemVer`.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let without_build = text.split_once('+').map_or(text, |(version, _)| version);
        let (core_text, pre_text) = match without_build.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (without_build, None),
        };
        let mut numbers = core_text.split('.');
        let mut core = [0u64; 3];
        for slot in &mut core {
            *slot = number(numbers.next()?)?;
        }
        if numbers.next().is_some() {
            return None;
        }
        let pre = match pre_text {
            None => Vec::new(),
            Some(pre) => pre.split('.').map(identifier).collect::<Option<Vec<_>>>()?,
        };
        Some(Self { core, pre })
    }
}

/// A number with no sign and no leading zero.
fn number(text: &str) -> Option<u64> {
    if text.is_empty()
        || !text.bytes().all(|byte| byte.is_ascii_digit())
        || (text.len() > 1 && text.starts_with('0'))
    {
        return None;
    }
    text.parse().ok()
}

fn identifier(text: &str) -> Option<Identifier> {
    if text.is_empty()
        || !text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return None;
    }
    if text.bytes().all(|byte| byte.is_ascii_digit()) {
        return number(text).map(Identifier::Number);
    }
    Some(Identifier::Word(text.to_owned()))
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.core.cmp(&other.core).then_with(|| {
            match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                // A release is above its own pre-releases.
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self.pre.cmp(&other.pre),
            }
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Whether `incoming` and `installed` are both `SemVer`s and `incoming` is the
/// greater.
pub(crate) fn is_greater(incoming: &str, installed: &str) -> bool {
    match (Version::parse(incoming), Version::parse(installed)) {
        (Some(incoming), Some(installed)) => incoming > installed,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_the_semver_order() {
        assert!(is_greater("0.2.0", "0.1.9"));
        assert!(is_greater("1.0.0", "0.99.99"));
        assert!(is_greater("1.0.10", "1.0.9"));
        assert!(!is_greater("1.0.0", "1.0.0"));
        assert!(!is_greater("1.0.0", "1.0.1"));
        // Build metadata does not count.
        assert!(!is_greater("1.0.0+b", "1.0.0+a"));
        // A release is above its pre-release; pre-releases compare by part.
        assert!(is_greater("1.0.0", "1.0.0-rc.1"));
        assert!(!is_greater("1.0.0-rc.1", "1.0.0"));
        assert!(is_greater("1.0.0-rc.2", "1.0.0-rc.1"));
        assert!(is_greater("1.0.0-rc.10", "1.0.0-rc.9"));
        assert!(is_greater("1.0.0-alpha.1", "1.0.0-alpha"));
        assert!(is_greater("1.0.0-alpha", "1.0.0-1"));
    }

    #[test]
    fn what_is_not_a_semver_is_never_greater() {
        for bad in [
            "1",
            "1.0",
            "1.0.0.0",
            "01.0.0",
            "a.b.c",
            "",
            "1.0.0-",
            "1.0.0-a..b",
        ] {
            assert!(Version::parse(bad).is_none(), "{bad:?}");
            assert!(!is_greater(bad, "0.0.1"), "{bad:?}");
            assert!(!is_greater("9.9.9", bad), "{bad:?}");
        }
    }
}
