//! What a save does: a refused value, a key job, the field being typed, the other sections.

use super::*;

/// A number a capability's setting refuses is said under the content in the
/// setting's words, leaves the saved value as it was and shows it again in
/// the box; an empty box is a clear, back to the default.
pub(crate) fn a_refused_setting_keeps_its_value_and_says_why(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let dir = tempfile::tempdir().unwrap();
    let (backend, saver) = with_sample_registry(&whole_config(), dir.path());
    let (handle, settings) =
        open_settings(&mut cx, backend, Show::section(NavSection::Capabilities));
    go_to(
        &mut cx,
        handle,
        &settings,
        "sample limit",
        NavSection::Capabilities,
        "Sample limit",
    );
    let limit = |saver: &Arc<Saver>| {
        saver
            .global()
            .capability_config_value("sample", "limit")
            .cloned()
    };
    let said = |cx: &mut HeadlessAppContext| cx.update(|cx| settings.read(cx).status().cloned());

    // The box is named by the field's own id, which is the page's alone, and
    // not by its words, which another field may share.
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, _| {
        assert!(window.try_find("i.set:sample/limit-box").is_some());
        assert!(window.try_find("Sample limit-box").is_none());
    })
    .unwrap();

    type_into(&mut cx, handle, &settings, "i.set:sample/limit", "12");
    assert_eq!(limit(&saver), Some(serde_json::json!(12)));

    for bad in ["21", "0", "lots"] {
        type_into(&mut cx, handle, &settings, "i.set:sample/limit", bad);
        frame(&mut cx, handle);
        assert_eq!(
            said(&mut cx),
            Some((
                settings::kit::Tone::Err,
                "Sample limit must be between 1 and 20.".to_string()
            )),
            "{bad}"
        );
        assert_eq!(limit(&saver), Some(serde_json::json!(12)), "{bad} kept it");
        assert_eq!(
            value_of(&mut cx, &settings, "i.set:sample/limit"),
            "12",
            "{bad}: the box shows the saved value again"
        );
    }

    // A good value ends the refusal's words.
    type_into(&mut cx, handle, &settings, "i.set:sample/limit", "8");
    assert_eq!(limit(&saver), Some(serde_json::json!(8)));
    assert_eq!(said(&mut cx), None, "the refusal is gone after a good save");

    type_into(&mut cx, handle, &settings, "i.set:sample/limit", "");
    assert_eq!(limit(&saver), None, "an empty box clears it");
}

/// The other eleven sections, drawn dark, for review: each is a page with its
/// own id, over a registry the way the app starts it.
/// A keyring whose writes wait at a gate until the test lets them through, so
/// a test can do things while a key is being written.
struct Gated {
    inner: MemoryStore,
    open: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
}

impl agent::credentials::CredentialStore for Gated {
    fn get(
        &self,
        account: &str,
    ) -> Result<Option<SecretString>, agent::credentials::CredentialError> {
        self.inner.get(account)
    }

    fn set(
        &self,
        account: &str,
        secret: &SecretString,
    ) -> Result<(), agent::credentials::CredentialError> {
        let (lock, wake) = &*self.open;
        let mut open = lock.lock().unwrap();
        while !*open {
            open = wake.wait(open).unwrap();
        }
        drop(open);
        self.inner.set(account, secret)
    }

    fn delete(&self, account: &str) -> Result<(), agent::credentials::CredentialError> {
        self.inner.delete(account)
    }

    fn is_available(&self) -> bool {
        true
    }
}

fn groq_without_key() -> Config {
    let mut cfg = Config::default();
    cfg.add_provider(
        name("Groq"),
        ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some("https://api.groq.com/openai/v1".to_string()),
            ..Default::default()
        },
    );
    cfg
}

/// A key job runs whole when its sheet closes: the keyring's entry and the
/// file's mark both land, a sheet opened meanwhile sees the busy state, and
/// the key field says `saving…`, then `•••••••• set`.
pub(crate) fn a_key_job_finishes_when_its_sheet_closes(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let groq = name("Groq");
    let gate = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let store = Arc::new(Gated {
        inner: MemoryStore::new(),
        open: Arc::clone(&gate),
    });
    let cfg = groq_without_key();
    let mut writer = ConfigWriter::new(dir.path().join("config.yaml"));
    writer.set_credentials(store.clone());
    let saver = Arc::new(Saver::new(cfg.clone(), cfg.clone(), writer));
    let (mut backend, _) = backend(&cfg, dir.path());
    backend.saver = saver.clone();
    let (handle, settings) = open_settings(&mut cx, backend.clone(), Show::provider(groq.clone()));
    assert_eq!(placeholder_of(&mut cx, &settings, "p.key"), "not set");
    type_into(&mut cx, handle, &settings, "p.key", "sk-closed-window");
    wait_until(&mut cx, "the write to start", |_| {
        saver.key_busy().is_some()
    });
    frame(&mut cx, handle);
    assert_eq!(placeholder_of(&mut cx, &settings, "p.key"), "saving…");
    // The sheet closes while the keyring has not answered.
    press(&mut cx, handle, "cmd-w");
    cx.settle();
    cx.update(|cx| assert!(settings::current(cx).is_none(), "the sheet is gone"));
    // A sheet opened meanwhile sees it, and starts nothing over it.
    let (reopened_handle, reopened) = open_settings(&mut cx, backend, Show::provider(groq.clone()));
    cx.update(|cx| assert!(reopened.read(cx).saving_key()));
    frame(&mut cx, reopened_handle);
    assert_eq!(placeholder_of(&mut cx, &reopened, "p.key"), "saving…");
    // The keyring answers: the job ends whole with no sheet of its own.
    {
        let (lock, wake) = &*gate;
        *lock.lock().unwrap() = true;
        wake.notify_all();
    }
    wait_until(&mut cx, "the job to end", |_| saver.key_busy().is_none());
    assert!(
        saver.global().providers[&groq].has_keyring_secret,
        "the file's mark followed the entry"
    );
    assert!(agent::credentials::read_provider_key(store.as_ref(), &groq)
        .unwrap()
        .is_some());
    frame(&mut cx, reopened_handle);
    assert_eq!(
        placeholder_of(&mut cx, &reopened, "p.key"),
        agent::present::Unset::Secret.render()
    );
}

/// What was typed last is saved by pressing a button, with no `enter`: Create
/// provider sees the key just typed.
pub(crate) fn pressing_create_saves_the_field_being_typed(mut cx: HeadlessAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryStore::new());
    let (backend, saver) = backend_keeping(&Config::default(), dir.path(), store.clone());
    let (handle, settings) = open_settings(&mut cx, backend, Show::default());
    frame(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("providers-add", cx);
    })
    .unwrap();
    frame(&mut cx, handle);
    for (id, text) in [
        ("p.name", "Work"),
        ("p.url", "http://127.0.0.1:9/v1"),
        ("p.key", "sk-typed-last"),
    ] {
        let input = cx
            .update(|cx| settings.read(cx).input_of(id))
            .expect("drawn");
        cx.update_window(handle.into(), |_, window, cx| {
            input.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
            window.input(text, cx);
        })
        .unwrap();
        frame(&mut cx, handle);
    }
    // No `enter` on the last one: the press of the button leaves it.
    frame(&mut cx, handle);
    scroll_to_the_end(&mut cx, handle, "provider-form");
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("provider-create", cx);
    })
    .unwrap();
    wait_until(&mut cx, "the provider to be created with its key", |_| {
        saver.key_busy().is_none() && saver.config().providers.contains_key(&name("Work"))
    });
    let entry = agent::credentials::read_provider_key(store.as_ref(), &name("Work"))
        .unwrap()
        .expect("the key was kept");
    assert!(entry.is_ok());
}

pub(crate) fn the_other_sections(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    use agent::model_ops::{ModelList, ModelListState};
    use agent::present::ActionWords;
    let dir = tempfile::tempdir().unwrap();
    let (backend, saver) = with_registry(&whole_config(), dir.path());
    saver.with_docs(|cfg, global, writer| {
        agent::mcp_config::add_server(cfg, global, writer, agent::mcp_config::STDIO);
        agent::mcp_config::add_server(cfg, global, writer, agent::mcp_config::HTTP);
    });
    let (handle, settings) = open_settings(&mut cx, backend, Show::default());
    cx.update(|cx| {
        settings.update(cx, |settings, cx| {
            let lists = ["Local Ollama", "Groq"]
                .into_iter()
                .map(|provider| ModelList {
                    provider: name(provider),
                    state: Arc::new(std::sync::Mutex::new(if provider == "Groq" {
                        ModelListState::Error("401 Unauthorized".into())
                    } else {
                        ModelListState::Loaded(vec![
                            "qwen3-coder".to_string(),
                            "llama3.2".to_string(),
                        ])
                    })),
                    fetch: None,
                    words: ActionWords::App,
                })
                .collect();
            settings.set_model_lists(lists, cx);
        });
    });
    // Appearance has its own board, with the Theme menu open, Context one
    // with a session in front (`context.rs`), and Security two (`security_boards`).
    for section in NavSection::ALL.into_iter().skip(1).filter(|section| {
        !matches!(
            section,
            NavSection::Appearance | NavSection::Context | NavSection::Security
        )
    }) {
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click(("settings-section", section as usize), cx);
        })
        .unwrap();
        let file = section.name().to_lowercase().replace(' ', "-");
        save(
            &mut cx,
            handle,
            out,
            &crate::golden::named(&format!("app-settings-{file}"), dark),
        );
    }
}
