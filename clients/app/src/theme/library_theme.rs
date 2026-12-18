//! The component library's theme (gpui-kit's), made from the tokens, so
//! that the library's widgets are drawn in the design's colours and faces.

use gpui_kit::{Hsla, Rgba};
use serde_json::json;

use super::{TextRole, Tokens};

pub(super) fn hex(color: Hsla) -> String {
    let Rgba {
        r: red,
        g: green,
        b: blue,
        a: alpha,
    } = color.to_rgb();
    let byte = |channel: f32| (channel * 255.0).round() as u8;
    if alpha >= 0.999 {
        format!("#{:02x}{:02x}{:02x}", byte(red), byte(green), byte(blue))
    } else {
        format!(
            "#{:02x}{:02x}{:02x}{:02x}",
            byte(red),
            byte(green),
            byte(blue),
            byte(alpha)
        )
    }
}

/// gpui-kit's theme JSON for one token set: every colour a library widget
/// draws, from the tokens.
pub(super) fn theme_config(
    name: &str,
    tokens: &Tokens,
    font: &str,
    mono: &str,
) -> serde_json::Value {
    let clear = hex(tokens.clear());
    json!({
        "name": name,
        "mode": if tokens.dark { "dark" } else { "light" },
        "font.size": tokens.size.rem(),
        "font.family": font,
        "mono_font.family": mono,
        "mono_font.size": TextRole::Ui.code_size_at(tokens.size),
        "radius": 6,
        "radius.lg": 10,
        "shadow": false,
        "colors": {
            "background": hex(tokens.bg),
            "foreground": hex(tokens.text),
            "border": hex(tokens.line),
            "input.border": hex(tokens.line),
            "ring": hex(tokens.hint),
            "caret": hex(tokens.accent),
            "selection.background": hex(tokens.accent_soft),
            "muted.background": hex(tokens.sunk),
            "muted.foreground": hex(tokens.muted),
            "accent.background": hex(tokens.raised),
            "accent.foreground": hex(tokens.text),
            "primary.background": hex(tokens.accent),
            "primary.foreground": hex(tokens.bg),
            "primary.hover.background": hex(tokens.accent),
            "primary.active.background": hex(tokens.accent),
            "secondary.background": hex(tokens.surface),
            "secondary.foreground": hex(tokens.text),
            "secondary.hover.background": hex(tokens.raised),
            "secondary.active.background": hex(tokens.raised),
            "button.background": hex(tokens.surface),
            "button.foreground": hex(tokens.text),
            "button.hover.background": hex(tokens.raised),
            "button.active.background": hex(tokens.raised),
            "sidebar.background": hex(tokens.sunk),
            "sidebar.foreground": hex(tokens.text),
            "sidebar.border": hex(tokens.line),
            "sidebar.accent.background": hex(tokens.raised),
            "sidebar.accent.foreground": hex(tokens.text),
            "sidebar.primary.background": hex(tokens.accent),
            "sidebar.primary.foreground": hex(tokens.bg),
            "title_bar.background": hex(tokens.sunk),
            "title_bar.border": hex(tokens.line),
            "list.background": hex(tokens.bg),
            "list.hover.background": hex(tokens.raised),
            "list.active.background": hex(tokens.raised),
            "list.active.border": hex(tokens.line),
            "popover.background": hex(tokens.surface),
            "popover.foreground": hex(tokens.text),
            "tab_bar.background": hex(tokens.sunk),
            "tab.background": clear,
            "tab.foreground": hex(tokens.muted),
            "tab.active.background": hex(tokens.bg),
            "tab.active.foreground": hex(tokens.text),
            "danger.background": hex(tokens.err),
            "danger.foreground": hex(tokens.bg),
            "success.background": hex(tokens.ok),
            "warning.background": hex(tokens.warn),
            "link": hex(tokens.accent),
            "scrollbar.background": clear,
            "scrollbar.thumb.background": hex(tokens.line),
            "scrollbar.thumb.hover.background": hex(tokens.hint),
            "switch.background": hex(tokens.line),
            "skeleton.background": hex(tokens.surface),
            "table.background": hex(tokens.bg),
            "table.head.background": hex(tokens.sunk),
            "table.active.background": hex(tokens.raised),
            "table.hover.background": hex(tokens.raised),
            "table.row.border": hex(tokens.line),
            "window.border": hex(tokens.line),
        },
        // Fenced code in an answer (`TextView`) and, later, the diffs: the
        // highlighter's colours from the tokens (`syn_*`, §4), so it never
        // falls back to gpui-component's own palette.
        "highlight": {
            "editor.foreground": hex(tokens.text),
            "editor.background": hex(tokens.surface),
            "editor.active_line.background": hex(tokens.raised),
            "editor.line_number": hex(tokens.hint),
            "editor.active_line_number": hex(tokens.muted),
            "editor.invisible": hex(tokens.line),
            "syntax": {
                "keyword": { "color": hex(tokens.accent) },
                "string": { "color": hex(tokens.chip_paste) },
                "string.escape": { "color": hex(tokens.chip_paste) },
                "number": { "color": hex(tokens.chip_image) },
                "boolean": { "color": hex(tokens.chip_image) },
                "constant": { "color": hex(tokens.chip_image) },
                "type": { "color": hex(tokens.tag_path) },
                "function": { "color": hex(tokens.text) },
                "property": { "color": hex(tokens.text) },
                "punctuation": { "color": hex(tokens.muted) },
                "comment": { "color": hex(tokens.hint), "font_style": "italic" },
            }
        }
    })
}
