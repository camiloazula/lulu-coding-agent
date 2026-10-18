use super::*;

/// The changes are saved to both configs, and the page reads them back.
fn state() -> (Arc<Config>, Arc<Config>, ConfigWriter) {
    let cfg = Arc::new(Config::default());
    let global = Arc::clone(&cfg);
    (cfg, global, ConfigWriter::test_sink())
}

#[test]
fn the_levels_are_ordered_and_the_chosen_one_is_marked() {
    let names: Vec<&str> = LEVELS.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["off", "error", "warn", "info", "debug", "trace"]);

    let (mut cfg, mut global, writer) = state();
    let chosen = |cfg: &Config| {
        level_options(cfg)
            .into_iter()
            .filter(|level| level.chosen)
            .map(|level| level.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(chosen(&cfg), [Config::default().logger.level().to_string()]);
    set_level("debug", &mut cfg, &mut global, &writer);
    assert_eq!(chosen(&cfg), ["debug"]);
    assert_eq!(chosen(&global), ["debug"]);
}

#[test]
fn the_logging_switch_flips() {
    let (mut cfg, mut global, writer) = state();
    let before = cfg.logger.enabled();
    toggle_logging(&mut cfg, &mut global, &writer);
    assert_eq!(cfg.logger.enabled(), !before);
    assert_eq!(global.logger.enabled(), !before);
    toggle_logging(&mut cfg, &mut global, &writer);
    assert_eq!(cfg.logger.enabled(), before);
    assert_eq!(
        logging_description("~/.lulu"),
        "Daily log files in ~/.lulu/logs"
    );
}

#[test]
fn the_telemetry_rows_are_saved_and_read_back() {
    let (mut cfg, mut global, writer) = state();
    let fields = telemetry_fields(&cfg);
    assert_eq!((fields.endpoint, fields.experiment_id), (None, None));

    let (was_enabled, was_capturing) = (fields.enabled, fields.capture_payloads);
    toggle_telemetry_enabled(&mut cfg, &mut global, &writer);
    toggle_capture_payloads(&mut cfg, &mut global, &writer);
    set_endpoint(
        " http://localhost:5000/v1/traces ",
        &mut cfg,
        &mut global,
        &writer,
    );
    set_experiment_id("7", &mut cfg, &mut global, &writer);

    for config in [&cfg, &global] {
        let fields = telemetry_fields(config);
        assert_eq!(fields.enabled, !was_enabled);
        assert_eq!(fields.capture_payloads, !was_capturing);
        assert_eq!(
            fields.endpoint.as_deref(),
            Some("http://localhost:5000/v1/traces")
        );
        assert_eq!(fields.experiment_id.as_deref(), Some("7"));
    }
    set_endpoint("", &mut cfg, &mut global, &writer);
    assert_eq!(telemetry_fields(&cfg).endpoint, None);

    // Leave the process as the test found it.
    toggle_telemetry_enabled(&mut cfg, &mut global, &writer);
    toggle_capture_payloads(&mut cfg, &mut global, &writer);
}
