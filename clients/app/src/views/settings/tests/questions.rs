//! A question the sheet draws, with no keyboard of its own, is for the page
//! it was asked on: leaving the page withdraws it.

use super::*;

/// `esc` with nothing open on the page: the sheet is closed.
fn sheet_closes_on_escape(sheet: &Sheet, cx: &mut TestAppContext) -> bool {
    sheet.update(cx, SettingsSheet::escape);
    !cx.update(|cx| sheet.opened.shell.read(cx).sheet_open())
}

#[gpui::test]
fn a_delete_question_goes_with_its_page(cx: &mut TestAppContext) {
    let sheet = sheet_at(cx, &rich_config(), NavSection::Providers);
    sheet.click(cx, "provider-delete");
    assert!(sheet.read(cx, |settings, _| settings.providers.asking_delete));
    sheet.go(cx, NavSection::Editor);
    assert!(!sheet.read(cx, |settings, _| settings.providers.asking_delete));
    assert!(sheet_closes_on_escape(&sheet, cx));
}

#[gpui::test]
fn a_servers_delete_question_goes_with_its_page(cx: &mut TestAppContext) {
    let sheet = sheet_at(cx, &rich_config(), NavSection::Mcp);
    sheet.show(cx, SettingsTarget::Server("mine".to_string()));
    // The question's button is at the foot of the form, below the window.
    sheet.update(cx, |settings, _, cx| {
        settings.scroll.scroll_to_bottom();
        cx.notify();
    });
    sheet.click(cx, "mcp-delete");
    assert!(sheet.read(cx, |settings, _| settings.mcp_servers.asking_delete));
    sheet.go(cx, NavSection::Editor);
    assert!(!sheet.read(cx, |settings, _| settings.mcp_servers.asking_delete));
    assert!(sheet_closes_on_escape(&sheet, cx));
}
