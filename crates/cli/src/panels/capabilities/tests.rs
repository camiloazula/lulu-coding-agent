use super::*;

struct SlotCap(&'static str);

impl Capability for SlotCap {
    fn name(&self) -> &'static str {
        self.0
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Slot("web-search")
    }
}

#[test]
fn multi_slot_children_are_always_radio_markers() {
    let disabled_selected = CapabilityNode {
        slot: Some("web-search"),
        id: "web-search-exa".into(),
        name: "Exa".into(),
        description: String::new(),
        selected: true,
        enabled: false,
        locked: false,
        multi_slot: true,
    };
    let enabled_unselected = CapabilityNode {
        selected: false,
        enabled: true,
        id: "web-search-tavily".into(),
        name: "Tavily".into(),
        ..disabled_selected.clone()
    };

    assert_eq!(capability_marker(&disabled_selected, false), "◉ ");
    assert_eq!(capability_marker(&enabled_unselected, false), "○ ");
    assert_eq!(capability_marker(&disabled_selected, true), "○ ");
}

#[test]
fn slot_pick_is_displayed_even_when_candidate_is_disabled() {
    let mut cfg = Config::default();
    cfg.set_capability_slot("web-search", "web-search-exa");
    cfg.capabilities
        .entry("web-search-exa".into())
        .or_default()
        .enabled = false;

    let caps: Vec<Arc<dyn Capability>> = vec![
        Arc::new(SlotCap("web-search-ddg")),
        Arc::new(SlotCap("web-search-exa")),
    ];

    let active = active_slot_picks(&cfg, &caps);
    assert_eq!(
        active.get("web-search").map(String::as_str),
        Some("web-search-exa")
    );
}
