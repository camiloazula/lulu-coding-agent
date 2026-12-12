//! Dispatch tests of status rows and live settings across capabilities.

use super::*;

/// Contributes one row per entry in `rows`, or panics when `rows` is empty.
struct StatusCap {
    tag: &'static str,
    rows: &'static [&'static str],
}

impl Capability for StatusCap {
    fn name(&self) -> &str {
        self.tag
    }
    fn status_rows(&self, _ctx: &CapabilityContext) -> Vec<StatusRow> {
        assert!(!self.rows.is_empty(), "status hook panic");
        self.rows
            .iter()
            .map(|value| StatusRow::new(self.tag, *value))
            .collect()
    }
}

#[test]
fn status_rows_concatenate_in_registration_order_and_a_panic_drops_only_its_rows() {
    let set = CapabilitySet::from(vec![
        Arc::new(StatusCap {
            tag: "a",
            rows: &["1", "2"],
        }) as Arc<dyn Capability>,
        Arc::new(StatusCap {
            tag: "boom",
            rows: &[],
        }),
        Arc::new(StatusCap {
            tag: "b",
            rows: &["3"],
        }),
    ]);
    let rows: Vec<_> = set
        .status_rows(&CapabilityContext::detached())
        .into_iter()
        .map(|row| format!("{}={}", row.field, row.value))
        .collect();
    assert_eq!(rows, vec!["a=1", "a=2", "b=3"]);
}

/// Declares the live settings named in `names` with `tag` as the default,
/// or panics when `names` is empty.
struct LiveCap {
    tag: &'static str,
    names: &'static [&'static str],
}

impl Capability for LiveCap {
    fn name(&self) -> &str {
        self.tag
    }
    fn live_settings(&self) -> Vec<LiveSetting> {
        assert!(!self.names.is_empty(), "live settings panic");
        self.names
            .iter()
            .map(|name| LiveSetting::new(name, vec![self.tag], self.tag))
            .collect()
    }
}

#[test]
fn live_settings_keep_the_first_declaration_of_a_name_and_a_panic_declares_nothing() {
    let set = CapabilitySet::from(vec![
        Arc::new(LiveCap {
            tag: "a",
            names: &["mode", "depth"],
        }) as Arc<dyn Capability>,
        Arc::new(LiveCap {
            tag: "boom",
            names: &[],
        }),
        Arc::new(LiveCap {
            tag: "b",
            names: &["mode", "width"],
        }),
    ]);
    let declared: Vec<_> = set
        .live_settings()
        .into_iter()
        .map(|setting| format!("{}={}", setting.name, setting.default))
        .collect();
    assert_eq!(declared, vec!["mode=a", "depth=a", "width=b"]);
}
