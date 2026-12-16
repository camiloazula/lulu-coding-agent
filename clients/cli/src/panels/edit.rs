//! The text helpers a panel's sheet uses.

pub(crate) fn pad(text: &str, width: usize) -> String {
    let len = crate::ui_text::display_width(text);
    match len.cmp(&width) {
        std::cmp::Ordering::Equal => text.to_string(),
        std::cmp::Ordering::Greater => crate::ui_text::truncate_to_width(text, width),
        std::cmp::Ordering::Less => {
            let mut out = text.to_string();
            out.push_str(&" ".repeat(width - len));
            out
        }
    }
}
