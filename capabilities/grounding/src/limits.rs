//! The caps the grounding checks keep to, and how a text is cut to them.

/// Cap on read paths listed back in the per-turn reminder (small-window safety).
pub(super) const MAX_LISTED_READS: usize = 20;
/// Cap on a stored target string (`bash` commands / search patterns can be long).
pub(super) const MAX_TARGET_LEN: usize = 200;
/// Cap on the re-injected build/test diagnostic so a wall of output can't blow
/// the prompt of a small-window model.
pub(super) const MAX_DIAGNOSTIC_LEN: usize = 2000;
/// Cap on packages checked per install command (bounds the network fan-out).
pub(super) const MAX_PKGS_CHECKED: usize = 20;
/// The most bytes of a path or a package name a refusal shows. A refusal that
/// reaches the model as a tool result is later cut to its first 199 bytes
/// (`capabilities_core::error_essentials`), `denied: ` included. The package
/// refusal is 159 bytes with `denied: ` and the longest registry name
/// (`crates.io`) around its name, so a name of 40 bytes fits it whole in 199.
pub(super) const REFUSAL_NAME_BYTES: usize = 40;

pub(super) fn truncate(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut cut = max;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &text[..cut])
}

/// `name`, a path or a package name, as a refusal shows it: whole up to
/// [`REFUSAL_NAME_BYTES`] bytes, else its end (a file's name, not the folders
/// above it) after a `…`.
pub(super) fn shown_name(name: &str) -> String {
    if name.len() <= REFUSAL_NAME_BYTES {
        return name.to_string();
    }
    let mut start = name.len() - (REFUSAL_NAME_BYTES - '…'.len_utf8());
    while !name.is_char_boundary(start) {
        start += 1;
    }
    format!("…{}", &name[start..])
}

#[cfg(test)]
mod tests;
