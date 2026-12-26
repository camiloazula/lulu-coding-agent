//! What the other commands do: effort and profile, skills, plugins, title, archive, resume.

use super::*;

/// `/effort <level>` saves the level for the model's provider, and
/// `/profile <name>` the profile, as the TUI's do; each also says so.
#[tokio::test]
async fn effort_and_profile_save_the_default() {
    let (config_file, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/effort high").await?;
            prompt(&cx, &session_id, "/profile claude").await?;
            Ok(harness.dir.0.join("config.yaml"))
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(
        text.contains("Saved as default: effort high for openai"),
        "{text}"
    );
    assert!(
        text.contains("Saved as default: profile claude; it reads "),
        "{text}"
    );
    assert_eq!(harness.seen.lock().unwrap().refreshes, 2);
    let saved = std::fs::read_to_string(&config_file).expect("the defaults are saved");
    assert!(saved.contains("profile: claude"), "{saved}");
    // The effort section keeps a level per provider: `openai: high`.
    assert!(saved.contains("      openai: high\n"), "{saved}");
}

/// `/skills off <name>` saves the switch and rebuilds the agent, as the TUI's
/// does, in the skills capability's words; `/skills remove` of a skill in
/// another agent's folder is refused without a question; a skill lulu made
/// is kept when the editor answers Keep; an unknown form says how to write
/// one.
#[tokio::test]
async fn skills_forms_save_the_switch_and_refuse_another_agents_skill() {
    let (config_file, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let skill = harness.dir.0.join(".agents/skills/theirs");
            std::fs::create_dir_all(&skill)
                .map_err(|error| util::internal_error(error.to_string()))?;
            std::fs::write(
                skill.join("SKILL.md"),
                "---\nname: theirs\ndescription: Theirs\n---\nBody\n",
            )
            .map_err(|error| util::internal_error(error.to_string()))?;
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/skills off theirs").await?;
            prompt(&cx, &session_id, "/skills remove theirs").await?;
            prompt(&cx, &session_id, "/skills new").await?;
            prompt(&cx, &session_id, "/skills new mine --project").await?;
            prompt(&cx, &session_id, "/skills remove mine").await?;
            Ok(harness.dir.0.join("config.yaml"))
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains("Skill theirs is off"), "{text}");
    assert!(
        text.contains("lulu removes only the skills in its own folders"),
        "{text}"
    );
    assert!(text.contains("Usage: /skills"), "{text}");
    assert!(text.contains("Created skill mine"), "{text}");
    assert!(text.contains("Kept skill mine."), "{text}");
    assert!(harness.dir.0.join(".lulu/skills/mine/SKILL.md").exists());
    assert_eq!(
        harness.seen.lock().unwrap().refreshes,
        2,
        "one rebuild a change, none for a kept skill"
    );
    let saved = std::fs::read_to_string(&config_file).expect("the switch is saved");
    // The switch is kept by the skill's folder, spelled as the platform
    // spells it.
    let switched_off = saved.lines().any(|line| {
        let entry = line.trim().trim_start_matches("- ");
        Path::new(entry.trim_matches(['\'', '"'])).ends_with(".agents/skills/theirs")
    });
    assert!(saved.contains("off:") && switched_off, "{saved}");
    assert!(harness
        .dir
        .0
        .join(".agents/skills/theirs/SKILL.md")
        .exists());
}

/// `/skills folder add <path>` saves the folder to the config and rebuilds the
/// agent, in the skills capability's words, and the skills in it are read; a
/// form the capability refuses (a path that leaves the workspace, removing a
/// convention's folder) changes and rebuilds nothing and says why; `folder
/// off` keeps the folder listed and stops reading it.
#[tokio::test]
async fn skills_folder_forms_save_the_folder_and_refuse_in_words() {
    let (config_file, harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let skill = harness.dir.0.join("tools/one");
            std::fs::create_dir_all(&skill)
                .map_err(|error| util::internal_error(error.to_string()))?;
            std::fs::write(
                skill.join("SKILL.md"),
                "---\nname: one\ndescription: One\n---\nBody\n",
            )
            .map_err(|error| util::internal_error(error.to_string()))?;
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/skills folder add ./tools/").await?;
            prompt(&cx, &session_id, "/skills folder add ../outside").await?;
            prompt(&cx, &session_id, "/skills folder remove .agents/skills").await?;
            prompt(&cx, &session_id, "/skills folder add").await?;
            prompt(&cx, &session_id, "/skills folder off tools").await?;
            Ok(harness.dir.0.join("config.yaml"))
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(
        text.contains(
            "Reading skills from tools in each project: its skills ask before they load."
        ),
        "{text}"
    );
    assert!(text.contains("`..` is not allowed"), "{text}");
    assert!(
        text.contains("turn it off with /skills folder off .agents/skills"),
        "{text}"
    );
    assert!(text.contains("Usage: /skills"), "{text}");
    assert!(
        text.contains("Skills folder tools is off: its skills are not read."),
        "{text}"
    );
    assert_eq!(
        harness.seen.lock().unwrap().refreshes,
        2,
        "one rebuild a change, none for a refusal"
    );
    let saved = std::fs::read_to_string(&config_file).expect("the folder is saved");
    assert!(
        saved.contains("folders:") && saved.contains("path: tools") && saved.contains("on: false"),
        "{saved}"
    );
    assert!(harness.dir.0.join("tools/one/SKILL.md").exists());
}

/// `/skills remove` of a skill lulu made asks the editor, and Remove deletes
/// its folder and rebuilds the agent.
#[tokio::test]
async fn skills_remove_deletes_a_lulu_skill_once_the_editor_answers_remove() {
    let ((), harness) = run(
        Script::new(),
        "delete",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/skills new mine --project").await?;
            prompt(&cx, &session_id, "/skills remove mine").await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains("Removed skill mine."), "{text}");
    assert!(!harness.dir.0.join(".lulu/skills/mine").exists());
    assert_eq!(harness.seen.lock().unwrap().refreshes, 2);
    let asked = &client.permission_requests;
    assert_eq!(asked.len(), 1, "one question, for the removal");
}

/// `/plugins trust`, `off` and `reload` save the change and rebuild the agent
/// in the plugins capability's words, as the TUI does; a removal the editor
/// answers Keep removes nothing; an unknown name and an unknown form are
/// refused in words.
#[tokio::test]
async fn plugins_forms_save_the_change_and_keep_a_plugin_the_editor_keeps() {
    // `trust` answers the trust question yes, and keeps the plugin when the
    // question is the removal's.
    let (config_file, harness) = run(
        Script::new(),
        "trust",
        Some("openai:alpha"),
        async |cx, harness| {
            let dir = write_project_plugin(&harness.dir.0, "acp-proj");
            assert!(dir.exists());
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/plugins trust acp-proj").await?;
            prompt(&cx, &session_id, "/plugins off acp-proj").await?;
            prompt(&cx, &session_id, "/plugins reload").await?;
            prompt(&cx, &session_id, "/plugins remove acp-proj").await?;
            prompt(&cx, &session_id, "/plugins remove missing").await?;
            prompt(&cx, &session_id, "/plugins on").await?;
            Ok(harness.dir.0.join("config.yaml"))
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains("Trusted plugin acp-proj"), "{text}");
    assert!(text.contains("Plugin acp-proj is off"), "{text}");
    assert!(text.contains("Reloaded skills: "), "{text}");
    assert!(text.contains("Reloaded plugins: "), "{text}");
    assert!(text.contains("Kept plugin acp-proj."), "{text}");
    assert!(text.contains("No plugin named missing"), "{text}");
    assert!(text.contains("Usage: /plugins"), "{text}");
    assert!(harness
        .dir
        .0
        .join(".lulu/plugins/acp-proj/plugin.json")
        .exists());
    assert_eq!(
        harness.seen.lock().unwrap().refreshes,
        3,
        "one rebuild a change and one for the reload, none for a kept plugin"
    );
    let saved = std::fs::read_to_string(&config_file).expect("the change is saved");
    assert!(
        saved.contains("trusted:") && saved.contains("off:"),
        "{saved}"
    );
}

/// `/plugins trust` asks the editor with what it would pin, and pins only on
/// `Trust`: `Keep asking`, a cancel or any other answer changes nothing.
#[tokio::test]
async fn plugins_trust_lists_the_plugin_and_pins_only_on_trust() {
    for answer in ["keep", "cancelled", "allow"] {
        let (config_file, harness) = run(
            Script::new(),
            answer,
            Some("openai:alpha"),
            async |cx, harness| {
                write_project_plugin(&harness.dir.0, "acp-proj");
                let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
                prompt(&cx, &session_id, "/plugins trust acp-proj").await?;
                Ok(harness.dir.0.join("config.yaml"))
            },
        )
        .await;
        let client = harness.client.lock().unwrap();
        let text = all_agent_text(&client);
        assert!(
            text.contains("Plugin acp-proj still asks before it loads."),
            "{answer}: {text}"
        );
        assert_eq!(harness.seen.lock().unwrap().refreshes, 0, "{answer}");
        let saved = std::fs::read_to_string(&config_file).unwrap_or_default();
        assert!(!saved.contains("trusted:"), "{answer}: {saved}");
        assert_eq!(client.permission_requests.len(), 1, "{answer}");
        let request = &client.permission_requests[0];
        assert_eq!(
            request.tool_call.fields.title.as_deref(),
            Some("Trust plugin acp-proj? Its hooks, skills and servers run without asking."),
            "{answer}"
        );
        let asked = serde_json::to_string(&request.tool_call.fields.content).unwrap();
        // In a code block, so that no word of the plugin's is read as
        // Markdown.
        assert!(
            asked.contains("```\\nacp-proj, a project plugin in .lulu/plugins/acp-proj")
                && asked.contains("hooks: ")
                && asked.contains("\\n```\""),
            "{asked}"
        );
        let options: Vec<(String, String)> = request
            .options
            .iter()
            .map(|option| (option.option_id.0.to_string(), option.name.clone()))
            .collect();
        assert_eq!(
            options,
            [
                ("trust".to_string(), "Trust".to_string()),
                ("keep".to_string(), "Keep asking".to_string())
            ]
        );
    }
}

/// `/plugins` lists the plugins of the home the server was given, not the
/// machine's `~/.lulu`.
#[tokio::test]
async fn the_plugins_list_reads_the_lulu_home_the_server_was_given() {
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            write_global_plugin(&harness.dir.0, "acp-home-plugin");
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/plugins").await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains("acp-home-plugin"), "{text}");
}

/// The skills `/skills <form>` finds are those of the homes the server was
/// given: lulu's skills, a plugin's, and the user's `~/.agents` and
/// `~/.claude` ones sit in the scenario's own folders; a skill that is only
/// in the machine's home is not found, so the forms never read (or remove)
/// what a developer keeps there.
#[tokio::test]
async fn the_skills_forms_read_the_homes_the_server_was_given() {
    use capability_skills::SkillsConfigExt as _;
    let mut cfg = alpha_config();
    cfg.set_skill_folder("~/.claude/skills", true);
    cfg.set_skill_folder("~/.codex/skills", true);
    let ((), harness) = run_with(
        Script::new(),
        cfg,
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let (lulu, user) = (lulu_home(&harness.dir.0), user_home(&harness.dir.0));
            write_skill(&lulu.skills_dir(), "acp-lulu-skill");
            write_skill(&user.join(".agents/skills"), "acp-agents-skill");
            write_skill(&user.join(".claude/skills"), "acp-claude-skill");
            write_global_plugin(&harness.dir.0, "acp-skills-plugin");
            write_skill(
                &lulu.plugins_dir().join("acp-skills-plugin/skills"),
                "acp-plugin-skill",
            );
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            for name in INJECTED_SKILLS
                .map(String::from)
                .into_iter()
                .chain(machine_skills())
            {
                prompt(&cx, &session_id, &format!("/skills off {name}")).await?;
            }
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    for name in INJECTED_SKILLS {
        assert!(
            text.contains(&format!("Skill {name} is off")),
            "{name} is listed: {text}"
        );
    }
    for name in machine_skills() {
        assert!(
            text.contains(&format!("No skill named {name};")),
            "{name} is only in the machine's home, and not listed: {text}"
        );
    }
}

/// The skills the scenario of [`the_skills_forms_read_the_homes_the_server_was_given`]
/// writes in its homes.
const INJECTED_SKILLS: [&str; 4] = [
    "acp-lulu-skill",
    "acp-agents-skill",
    "acp-claude-skill",
    "acp-plugin-skill",
];

/// The names of the skills the machine's own home holds in the folders lulu
/// reads (only their names are read), whatever the scenario writes.
fn machine_skills() -> Vec<String> {
    let machine = capability_skills::SkillHomes::machine();
    let mut folders = vec![machine.lulu.skills_dir()];
    if let Some(user) = &machine.user {
        folders.extend([".agents", ".claude", ".codex"].map(|name| user.join(name).join("skills")));
    }
    if let Ok(plugins) = std::fs::read_dir(machine.lulu.plugins_dir()) {
        folders.extend(plugins.flatten().map(|plugin| plugin.path().join("skills")));
    }
    let mut names: Vec<String> = folders
        .iter()
        .filter_map(|folder| std::fs::read_dir(folder).ok())
        .flatten()
        .flatten()
        .filter(|skill| skill.path().join("SKILL.md").is_file())
        .filter_map(|skill| skill.file_name().into_string().ok())
        .filter(|name| !INJECTED_SKILLS.contains(&name.as_str()))
        .filter(|name| !name.contains(char::is_whitespace))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// `/plugins remove` asks the editor, and Remove deletes the folder and
/// rebuilds the agent.
#[tokio::test]
async fn plugins_remove_deletes_the_folder_once_the_editor_answers_remove() {
    let ((), harness) = run(
        Script::new(),
        "delete",
        Some("openai:alpha"),
        async |cx, harness| {
            write_project_plugin(&harness.dir.0, "acp-gone");
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/plugins remove acp-gone").await?;
            Ok(())
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let text = all_agent_text(&client);
    assert!(text.contains("Removed plugin acp-gone."), "{text}");
    assert!(!harness.dir.0.join(".lulu/plugins/acp-gone").exists());
    assert_eq!(harness.seen.lock().unwrap().refreshes, 1);
    assert_eq!(client.permission_requests.len(), 1, "one question");
}

/// `/title <words>` names the thread's saved conversation, in the SDK's
/// words; before anything is saved it says to send a message first.
#[tokio::test]
async fn title_names_the_threads_saved_conversation() {
    let ((), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/title too early").await?;
            harness
                .store
                .save_transcript(
                    RESERVED_ID,
                    &[Message::user("fix the bridge")],
                    "openai:alpha",
                    &harness.dir.0.to_string_lossy(),
                )
                .await
                .map_err(|error| util::internal_error(error.to_string()))?;
            prompt(&cx, &session_id, "/title  Bridge   rewrite").await?;
            prompt(&cx, &session_id, "/title").await?;
            Ok(())
        },
    )
    .await;
    let titled = harness.store.session_meta(RESERVED_ID).await.unwrap();
    assert_eq!(titled.title.as_deref(), Some("Bridge rewrite"));
    let client = harness.client.lock().unwrap();
    let said = agent_messages(&client);
    assert_eq!(
        said,
        [
            format!("✗ {}", agent::present::TITLE_NOTHING_SAVED),
            "Session titled: Bridge rewrite".to_string(),
            format!("✗ {}", agent::present::TITLE_USAGE),
        ]
    );
}

/// `/archive` puts the thread's saved conversation away and continues the
/// thread in a new one: the editor's session id is the same, the archived
/// conversation is kept (the next turn does not write over it), and before
/// anything is saved it says to send a message first.
#[tokio::test]
async fn archive_puts_the_threads_conversation_away_and_moves_the_thread_on() {
    let ((), harness) = run(
        Script::new().on("hello", approval_turn()),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
            prompt(&cx, &session_id, "/archive").await?;
            harness
                .store
                .save_transcript(
                    RESERVED_ID,
                    &[Message::user("fix the bridge")],
                    "openai:alpha",
                    &harness.dir.0.to_string_lossy(),
                )
                .await
                .map_err(|error| util::internal_error(error.to_string()))?;
            prompt(&cx, &session_id, "/archive").await?;
            prompt(&cx, &session_id, "hello").await?;
            Ok(())
        },
    )
    .await;
    let kept = harness.store.session_meta(RESERVED_ID).await.unwrap();
    assert!(kept.archived, "kept, and put away");
    assert_eq!(
        harness
            .store
            .load_transcript(RESERVED_ID)
            .await
            .unwrap()
            .len(),
        1,
        "the next turn did not write over it"
    );
    let client = harness.client.lock().unwrap();
    assert_eq!(
        agent_messages(&client)[..2],
        [
            agent::present::ARCHIVE_NOTHING_SAVED.to_string(),
            format!(
                "Archived fix the bridge. This thread continues in a new session: `{NEXT_RESERVED_ID}`."
            ),
        ]
    );
    let seen = harness.seen.lock().unwrap();
    assert_eq!(seen.resets, [RESERVED_ID], "its session boundary ran");
    assert_eq!(seen.chat_sessions, [NEXT_RESERVED_ID]);
}

/// `/resume list` leaves archived sessions out and `/resume --archived` lists
/// them alone, marked; loading an archived one restores it and says so.
#[tokio::test]
async fn resume_list_leaves_archived_out_and_archived_lists_them_alone() {
    let ((kept, away), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_a = initialize_and_open(&cx, &harness.dir.0).await?;
            let kept = saved_session(harness).await?;
            let away = saved_session(harness).await?;
            agent::sessions::archive(harness.store.as_ref(), &away, false).await;
            // The agent's load takes an archived session out of the archive and
            // says so (tested in the session layer); the fake answers as it would.
            harness
                .seen
                .lock()
                .unwrap()
                .restores
                .insert(away.clone(), "Restored earlier".to_string());
            prompt(&cx, &session_a, "/resume list").await?;
            prompt(&cx, &session_a, "/resume --archived").await?;
            prompt(&cx, &session_a, &format!("/resume load {away}")).await?;
            Ok((kept, away))
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let said = agent_messages(&client);
    assert!(
        said[0].contains(&kept) && !said[0].contains(&away),
        "{}",
        said[0]
    );
    assert!(
        said[1].contains(&away) && !said[1].contains(&kept),
        "{}",
        said[1]
    );
    assert!(said[1].contains("archived"), "marked: {}", said[1]);
    assert!(said[2].contains("Restored earlier"), "{}", said[2]);
}

/// `/resume list` puts the pinned sessions first, in pin order, and marks them
/// `pinned` in a State column; with no pin the table has no State column.
#[tokio::test]
async fn resume_list_puts_pinned_sessions_first_and_marks_them() {
    let ((oldest, newest), harness) = run(
        Script::new(),
        "allow",
        Some("openai:alpha"),
        async |cx, harness| {
            let session_a = initialize_and_open(&cx, &harness.dir.0).await?;
            let oldest = saved_session(harness).await?;
            let newest = saved_session(harness).await?;
            prompt(&cx, &session_a, "/resume list").await?;
            agent::sessions::pin(harness.store.as_ref(), &oldest, true).await;
            prompt(&cx, &session_a, "/resume list").await?;
            Ok((oldest, newest))
        },
    )
    .await;
    let client = harness.client.lock().unwrap();
    let said = agent_messages(&client);
    assert!(
        !said[0].contains("State") && !said[0].contains("pinned"),
        "{}",
        said[0]
    );
    let (first, second) = (
        said[1].find(&oldest).unwrap(),
        said[1].find(&newest).unwrap(),
    );
    assert!(first < second, "the pinned one first: {}", said[1]);
    assert!(said[1].contains("State"), "{}", said[1]);
    let pinned_row = said[1].lines().find(|line| line.contains(&oldest)).unwrap();
    assert!(pinned_row.contains("pinned"), "{pinned_row}");
    let other_row = said[1].lines().find(|line| line.contains(&newest)).unwrap();
    assert!(!other_row.contains("pinned"), "{other_row}");
}

/// `/resume delete <id>` asks first: a permission request titled
/// `Delete session <id>?` with `Delete` and `Keep`; only `Delete` deletes,
/// and a question closed unanswered keeps the session, over the wire.
#[tokio::test]
async fn resume_delete_asks_and_deletes_only_on_delete() {
    // A question the editor closes unanswered keeps the session too.
    for (answer, deleted) in [("delete", true), ("keep", false), ("cancelled", false)] {
        let ((), harness) = run(
            Script::new(),
            answer,
            Some("openai:alpha"),
            async |cx, harness| {
                let session_id = initialize_and_open(&cx, &harness.dir.0).await?;
                harness
                    .store
                    .save_transcript(
                        "20250101-000000-old",
                        &[Message::user("old")],
                        "openai:alpha",
                        &harness.dir.0.to_string_lossy(),
                    )
                    .await
                    .map_err(|error| util::internal_error(error.to_string()))?;
                prompt(&cx, &session_id, "/resume delete 20250101-000000-old").await?;
                Ok(())
            },
        )
        .await;
        assert_eq!(
            harness
                .store
                .load_transcript("20250101-000000-old")
                .await
                .is_err(),
            deleted,
            "{answer}"
        );
        let client = harness.client.lock().unwrap();
        // `Keep` says nothing; `Delete` says what it deleted.
        assert_eq!(
            all_agent_text(&client).contains("Session deleted"),
            deleted,
            "{answer}"
        );
        if !deleted {
            assert_eq!(all_agent_text(&client), "", "{answer}");
        }
        assert_eq!(client.permission_requests.len(), 1, "{answer}");
        let request = &client.permission_requests[0];
        // The question's call is settled, so the editor's entry does not
        // stay pending: done on `Delete`, failed on `Keep`.
        let settled = client.updates.iter().rev().find_map(|update| match update {
            SessionUpdate::ToolCallUpdate(update)
                if update.tool_call_id == request.tool_call.tool_call_id =>
            {
                update.fields.status
            }
            _ => None,
        });
        assert_eq!(
            serde_json::to_value(settled).unwrap(),
            json!(if deleted { "completed" } else { "failed" }),
            "{answer}"
        );
        assert_eq!(
            request.tool_call.fields.title.as_deref(),
            Some("Delete session 20250101-000000-old?")
        );
        let options: Vec<(String, String)> = request
            .options
            .iter()
            .map(|option| (option.option_id.0.to_string(), option.name.clone()))
            .collect();
        assert_eq!(
            options,
            [
                ("delete".to_string(), "Delete".to_string()),
                ("keep".to_string(), "Keep".to_string())
            ]
        );
    }
}
