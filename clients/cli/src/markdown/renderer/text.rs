/// Targeted normalization for "decorative number" Unicode the model emits
/// as list markers (`1️⃣ Item`, `① Item`). We only touch these specific
/// sequences — no broad transliteration — so legitimate Unicode content
/// (CJK names, accented letters, em-dashes, smart quotes) flows through
/// unchanged.
///
/// Handled:
///   - Keycap digits: `0️⃣`–`9️⃣` (digit + U+FE0F + U+20E3) → ASCII digit + `.`
///   - Enclosed numerics: `①`–`⑳` (U+2460..) and `⑴`–`⒇` (U+2474..) → digit + `.`
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn normalize_decorative_digits(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];

        // Keycap sequence: digit, optional U+FE0F variation selector,
        // then U+20E3 combining enclosing keycap.
        if c.is_ascii_digit() {
            let mut j = i + 1;
            if chars.get(j) == Some(&'\u{FE0F}') {
                j += 1;
            }
            if chars.get(j) == Some(&'\u{20E3}') {
                out.push(c);
                out.push('.');
                i = j + 1;
                continue;
            }
        }

        // Circled digits 1–20 at U+2460..U+2473 → "1." .. "20."
        if ('\u{2460}'..='\u{2473}').contains(&c) {
            let n = (c as u32 - 0x2460) + 1;
            let _ = write!(out, "{n}.");
            i += 1;
            continue;
        }
        // Parenthesized digits 1–20 at U+2474..U+2487 → "(1)" .. "(20)"
        if ('\u{2474}'..='\u{2487}').contains(&c) {
            let n = (c as u32 - 0x2474) + 1;
            let _ = write!(out, "({n})");
            i += 1;
            continue;
        }
        // Digits with trailing period U+2488..U+249B → "1." .. "20."
        if ('\u{2488}'..='\u{249B}').contains(&c) {
            let n = (c as u32 - 0x2488) + 1;
            let _ = write!(out, "{n}.");
            i += 1;
            continue;
        }

        out.push(c);
        i += 1;
    }
    out
}
/// Strip TL;DR / TLDR / TL:DR tokens from the source text. Case-
/// insensitive literal substring removal — no attempt to identify
/// surrounding markdown structure.
pub(super) fn strip_tldr_sections(text: &str) -> String {
    const NEEDLES: &[&str] = &["tl;dr", "tl:dr", "tldr"];
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        let mut matched = 0;
        for needle in NEEDLES {
            let nb = needle.as_bytes();
            if i + nb.len() <= bytes.len() && bytes[i..i + nb.len()].eq_ignore_ascii_case(nb) {
                matched = nb.len();
                break;
            }
        }
        if matched > 0 {
            i += matched;
        } else {
            // Copy one UTF-8 character (handles multi-byte safely).
            let ch_start = i;
            let ch_end = ch_start + text[ch_start..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&text[ch_start..ch_end]);
            i = ch_end;
        }
    }
    out
}
