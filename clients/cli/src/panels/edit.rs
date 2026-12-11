//! The text helpers a panel's sheet uses.

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
