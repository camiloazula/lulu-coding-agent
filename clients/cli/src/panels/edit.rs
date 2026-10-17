//! The text helpers a panel's sheet uses.

pub(crate) fn pad(s: &str, w: usize) -> String {
    let len = crate::ui_text::display_width(s);
    match len.cmp(&w) {
        std::cmp::Ordering::Equal => s.to_string(),
        std::cmp::Ordering::Greater => crate::ui_text::truncate_to_width(s, w),
        std::cmp::Ordering::Less => {
            let mut out = s.to_string();
            out.push_str(&" ".repeat(w - len));
            out
        }
    }
}

/// Append a clipboard paste to a single-line edit buffer, dropping control
/// characters. Bracketed paste delivers the clipboard verbatim, including any
/// trailing newline or embedded tabs; stripping them keeps a multi-line
/// clipboard from corrupting a single-line field (API key, base URL) or
/// smuggling in a literal newline that a sheet would treat as a field-save.
pub(crate) fn paste_into_buffer(buf: &mut String, s: &str) {
    buf.extend(s.chars().filter(|c| !c.is_control()));
}
