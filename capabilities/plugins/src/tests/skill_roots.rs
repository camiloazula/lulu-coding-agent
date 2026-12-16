//! A plugin's skills folder as a skill root: what loads, what is skipped, the roots.

use super::*;

// ---------------------------------------------------------------------------
// Skills: a plugin's `skills/` is a skill root, checked here and read by
// `capability-skills`.
// ---------------------------------------------------------------------------

fn skill_text(name: &str) -> String {
    format!("---\nname: {name}\ndescription: {name}\n---\nbody\n")
}

fn skill_findings(plugin: &Plugin) -> Vec<String> {
    plugin
        .findings
        .iter()
        .filter(|finding| finding.component == Component::Skills)
        .inspect(|finding| assert_eq!(finding.rung, Rung::Skipped, "{finding:?}"))
        .map(|finding| finding.message.clone())
        .collect()
}

/// One valid skill, one whose name is not its folder's, one a folder deeper
/// down: exactly the valid one loads, the second is reported on the plugin,
/// and the nested one is not looked for.
#[test]
fn a_plugin_loads_its_valid_skill_and_reports_the_bad_one() {
    let fixture = Fx::new();
    let dir = fixture.plugin(Scope::Global, "notes");
    write(&dir, "skills/good/SKILL.md", &skill_text("good"));
    write(&dir, "skills/wrong/SKILL.md", &skill_text("other"));
    write(&dir, "skills/group/inner/SKILL.md", &skill_text("inner"));
    write(&dir, "skills/stray.md", "not a skill folder");
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "notes");
    assert_eq!(plugin.skills, ["good"]);
    let reported = skill_findings(plugin);
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert!(
        reported[0].starts_with("skills/wrong:") && reported[0].contains("must match"),
        "{reported:?}"
    );
}

#[test]
fn a_skill_with_bad_frontmatter_is_skipped_and_its_siblings_load() {
    let fixture = Fx::new();
    let dir = fixture.plugin(Scope::Global, "notes");
    write(&dir, "skills/a/SKILL.md", &skill_text("a"));
    write(&dir, "skills/b/SKILL.md", "no frontmatter at all");
    write(&dir, "skills/c/SKILL.md", &skill_text("c"));
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "notes");
    assert_eq!(plugin.skills, ["a", "c"]);
    assert_eq!(skill_findings(plugin).len(), 1);
}

#[cfg(unix)]
#[test]
fn a_linked_skill_folder_or_skill_file_is_skipped_even_inside_the_plugin() {
    let fixture = Fx::new();
    let dir = fixture.plugin(Scope::Global, "notes");
    write(&dir, "skills/real/SKILL.md", &skill_text("real"));
    write(&dir, "elsewhere/inside/SKILL.md", &skill_text("inside"));
    symlink(&dir.join("elsewhere/inside"), &dir.join("skills/inside"));
    write(&dir, "skills/filelink/real.md", &skill_text("filelink"));
    symlink(
        &dir.join("skills/filelink/real.md"),
        &dir.join("skills/filelink/SKILL.md"),
    );
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "notes");
    assert_eq!(plugin.skills, ["real"]);
    let reported = skill_findings(plugin);
    assert_eq!(reported.len(), 2, "{reported:?}");
    assert!(reported
        .iter()
        .any(|message| message.starts_with("skills/inside:")));
    assert!(reported
        .iter()
        .any(|message| message.starts_with("skills/filelink:")));
}

/// A link is not a folder `capability-skills` reads, so it does not take one
/// of the skills' places under the cap: the skills checked are the ones read.
#[cfg(unix)]
#[test]
fn a_linked_skill_folder_does_not_count_toward_the_cap() {
    use capabilities_core::skill_md::MAX_SKILLS_PER_ROOT;
    let fixture = Fx::new();
    let dir = fixture.plugin(Scope::Global, "notes");
    for at in 0..MAX_SKILLS_PER_ROOT {
        let name = format!("s{at:02}");
        write(&dir, &format!("skills/{name}/SKILL.md"), &skill_text(&name));
    }
    // Sorted first, so before the fix it took the first place.
    symlink(&dir.join("skills/s00"), &dir.join("skills/a-link"));
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "notes");
    assert_eq!(plugin.skills.len(), MAX_SKILLS_PER_ROOT);
    let reported = skill_findings(plugin);
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert!(reported[0].starts_with("skills/a-link:"), "{reported:?}");
}

/// A `skills` that is a file invalidates the skills and nothing else.
#[test]
fn a_skills_file_leaves_the_plugins_hooks_and_servers_loaded() {
    let fixture = Fx::new();
    let dir = fixture.full_plugin(Scope::Global, "notes");
    std::fs::remove_dir_all(dir.join("skills")).unwrap();
    write(&dir, "skills", "not a folder");
    let found = fixture.discover();
    let plugin = loaded(&found, Scope::Global, "notes");
    assert!(plugin.skills_dir.is_none() && plugin.skills.is_empty());
    assert!(plugin.mcp_file.is_some());
    assert_eq!(plugin.hook_count(), 2);
    assert!(
        plugin
            .findings
            .iter()
            .any(|finding| finding.rung == Rung::TypeInvalid
                && finding.component == Component::Skills)
    );
    let cfg = config::Config::default();
    assert!(
        crate::skill_roots(&cfg, &fixture.roots()).is_empty(),
        "no skills folder, no root"
    );
}

#[test]
fn the_roots_are_the_plugins_that_are_on_and_trusted() {
    let fixture = Fx::new();
    let on = fixture.full_plugin(Scope::Global, "on");
    let off = fixture.full_plugin(Scope::Global, "off");
    fixture.full_plugin(Scope::Global, "no-skills");
    std::fs::remove_dir_all(fixture.dir(Scope::Global, "no-skills").join("skills")).unwrap();
    let project = fixture.full_plugin(Scope::Project, "proj");
    let mut cfg = config::Config::default();
    cfg.set_plugin_on(&off.display().to_string(), false);

    let names = |cfg: &config::Config| -> Vec<String> {
        crate::skill_roots(cfg, &fixture.roots())
            .into_iter()
            .map(|root| root.plugin)
            .collect()
    };
    // The project plugin asks first; the off one is out.
    assert_eq!(names(&cfg), ["on"]);
    let roots = crate::skill_roots(&cfg, &fixture.roots());
    assert_eq!(roots[0].plugin_dir, on);

    // Pinned to its content, the project plugin counts, after the global ones.
    let hash = content_hash(&project).unwrap();
    cfg.set_plugin_trust_pin(format!("{}:proj", fixture.workspace.path().display()), hash);
    assert_eq!(names(&cfg), ["on", "proj"]);

    // A change to the folder drops the pin.
    write(&project, "skills/one/SKILL.md", &skill_text("changed"));
    assert_eq!(names(&cfg), ["on"]);

    // Switched on again, the off plugin is back.
    cfg.set_plugin_on(&off.display().to_string(), true);
    assert_eq!(names(&cfg), ["off", "on"]);
}

#[test]
fn the_capability_hands_its_roots_to_skills_as_a_resource() {
    let fixture = Fx::new();
    fixture.full_plugin(Scope::Global, "notes");
    let capability = fixture.capability();
    let provider = capabilities_core::Provided::of(&capability)
        .take::<dyn capabilities_core::PluginSkillRoots>()
        .expect("the plugins capability contributes the roots");
    // Asked before it has configured at all, as skills asks in a rebuild.
    let roots = provider.skill_roots(&config::Config::default());
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].plugin, "notes");
}
