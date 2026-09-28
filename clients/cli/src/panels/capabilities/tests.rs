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

struct MandatoryCap(&'static str);

impl Capability for MandatoryCap {
    fn name(&self) -> &'static str {
        self.0
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Mandatory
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
        active: false,
        locked: false,
        multi_slot: true,
    };
    let enabled_unselected = CapabilityNode {
        selected: false,
        enabled: true,
        active: false,
        id: "web-search-tavily".into(),
        name: "Tavily".into(),
        ..disabled_selected.clone()
    };

    assert_eq!(
        capability_marker(&disabled_selected, false),
        Marker::Choice(true)
    );
    assert_eq!(
        capability_marker(&enabled_unselected, false),
        Marker::Choice(false)
    );
    assert_eq!(
        capability_marker(&disabled_selected, true),
        Marker::Choice(false)
    );
    // As wide as the words, so an option's name lines up with a toggle's.
    assert_eq!(Marker::Choice(true).span().content, "●      ");
    assert_eq!(Marker::Choice(false).span().content, "○      ");
}

/// A toggle says its state in a word, in one column, so no glyph means two
/// things; a locked capability says `locked` whatever its group does.
#[test]
fn toggles_say_on_off_mixed_or_locked() {
    let cap = CapabilityNode {
        slot: None,
        id: "browser".into(),
        name: "Browser".into(),
        description: String::new(),
        selected: false,
        enabled: true,
        active: true,
        locked: false,
        multi_slot: false,
    };
    let locked = CapabilityNode {
        locked: true,
        ..cap.clone()
    };
    let off = CapabilityNode {
        enabled: false,
        ..cap.clone()
    };
    assert_eq!(capability_marker(&cap, false), Marker::On);
    assert_eq!(
        capability_marker(&cap, true),
        Marker::Off,
        "its group is off"
    );
    assert_eq!(capability_marker(&off, false), Marker::Off);
    assert_eq!(capability_marker(&locked, true), Marker::Locked);
    let words: Vec<String> = [Marker::On, Marker::Off, Marker::Mixed, Marker::Locked]
        .iter()
        .map(|marker| marker.span().content.to_string())
        .collect();
    assert_eq!(words, ["on     ", "off    ", "mixed  ", "locked "]);
    let locked_style = Marker::Locked.span().style;
    assert!(locked_style.add_modifier.contains(Modifier::ITALIC));
    assert_eq!(Marker::On.span().style.fg, Some(theme().ok));
    let group = render_group_row("Web search", GroupState::Mixed, false);
    assert_eq!(group.spans[1].content, "mixed  ");
}

#[test]
fn disabled_configured_slot_is_not_effectively_selected() {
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

    let statuses = capability_statuses_from(&cfg, &caps);
    let exa = statuses
        .iter()
        .find(|status| status.capability().name() == "web-search-exa")
        .expect("Exa status exists");
    assert!(!exa.enabled());
    assert!(!exa.selected());
    assert!(!exa.active());
}

#[test]
fn mandatory_capabilities_render_as_locked_capabilities_not_group() {
    let caps: Vec<Arc<dyn Capability>> = vec![
        Arc::new(MandatoryCap("profile")),
        Arc::new(MandatoryCap("redaction")),
    ];

    let groups = group_capabilities(&caps);

    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].label, "Profile");
    assert_eq!(groups[1].label, "Redaction");
    assert!(
        groups.iter().all(|group| group.caps.len() == 1),
        "mandatory capabilities should not be nested under a parent group"
    );
    assert!(
        groups.iter().all(|group| group.label != "Mandatory"),
        "locked mandatory capabilities should not need a Mandatory section"
    );
}
