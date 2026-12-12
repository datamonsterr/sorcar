#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::sidebar::{AgentState, SidebarModel, StatusGlyph, next_workspace_chord};
use super::workspace_actions::WorkspaceActions;
use super::{onboarding::*, palette::*, settings::*, theme::*, toasts::*};
use crate::model::keymap::Context;
use crate::model::keymap::{Action, Keymap, Platform};
use sorcar_core::store::Store;
use sorcar_core::{ProjectKind, WorkspaceId};
use sorcar_git::worktree::{CreateOptions, RemoveOptions};
use std::collections::BTreeMap;
use std::path::PathBuf;
#[test]
fn ui_009_new_term_ranks_new_terminal() {
    let items = search(
        "new term",
        &[Action::NewTerminal, Action::NewWorkspace],
        &Keymap::default_for(Platform::Linux),
        Platform::Linux,
        &[],
    );
    assert!(matches!(items.first(),Some(PaletteItem::Command{label,..}) if label=="New Terminal"));
}
#[test]
fn ui_009_unmatched_workspace_offers_creation() {
    let items = search(
        "alpha",
        &[],
        &Keymap::default_for(Platform::Linux),
        Platform::Linux,
        &[],
    );
    assert_eq!(
        items.last(),
        Some(&PaletteItem::CreateWorkspace("alpha".into()))
    );
}
#[test]
fn ui_009_empty_query_lists_recent_workspaces_and_commands() {
    let workspace = sample_workspace("w1", "recent");
    let items = search(
        "",
        &[Action::NewTerminal],
        &Keymap::default_for(Platform::Linux),
        Platform::Linux,
        &[workspace],
    );
    assert!(matches!(items.first(), Some(PaletteItem::Workspace { name, .. }) if name == "recent"));
    assert!(items.iter().any(|item| matches!(item, PaletteItem::Command { label, chord:Some(_), .. } if label == "New Terminal")));
}

#[test]
fn ui_009_command_rows_include_platform_keymap_chord() {
    for platform in [Platform::Linux, Platform::Mac, Platform::Windows] {
        let keymap = Keymap::default_for(platform);
        let items = search("", &[Action::NewTerminal], &keymap, platform, &[]);
        assert!(
            matches!(items.first(), Some(PaletteItem::Command { chord:Some(text), .. }) if text == if platform == Platform::Mac { "Cmd+T" } else { "Ctrl+T" })
        );
    }
}

#[test]
fn ui_010_rows_carry_status_glyph_and_unread() {
    let project = sample_project();
    let workspaces = [
        sample_workspace("working", "working"),
        sample_workspace("waiting", "waiting"),
        sample_workspace("done", "done"),
        sample_workspace("failed", "failed"),
    ];
    let states = BTreeMap::from([
        (workspaces[0].id.clone(), AgentState::Working),
        (workspaces[1].id.clone(), AgentState::Waiting),
        (workspaces[2].id.clone(), AgentState::Done),
        (workspaces[3].id.clone(), AgentState::Failed),
    ]);
    let mut rows = workspaces.to_vec();
    rows[2].unread = true;
    let model = SidebarModel::new(&[project], &rows, Some(workspaces[0].id.clone()), states);
    let values: Vec<_> = model.groups[0]
        .rows
        .iter()
        .map(|row| (row.status, row.unread))
        .collect();
    assert_eq!(
        values,
        [
            (StatusGlyph::Spinner, false),
            (StatusGlyph::Question, false),
            (StatusGlyph::Done, true),
            (StatusGlyph::Error, false)
        ]
    );
}

#[test]
fn ui_010_mod_shift_down_activates_next_workspace() {
    let store = Store::open_in_memory().unwrap();
    let project = sample_project();
    store.insert_project(&project).unwrap();
    let a = sample_workspace("a", "a");
    let b = sample_workspace("b", "b");
    store.upsert_workspace(&a).unwrap();
    store.upsert_workspace(&b).unwrap();
    store.set_active_workspace(Some(&b.id)).unwrap();
    let keymap = Keymap::default_for(Platform::Linux);
    let chord = next_workspace_chord(Platform::Linux);
    assert_eq!(
        keymap.lookup(&chord, Context::Global),
        Some(Action::NextWorkspace)
    );
    let mut model = SidebarModel::new(
        &[project],
        &[a.clone(), b.clone()],
        Some(b.id.clone()),
        BTreeMap::new(),
    );
    assert_eq!(model.next(&store).unwrap(), Some(a.id.clone()));
    assert_eq!(model.next(&store).unwrap(), Some(b.id.clone()));
}

#[test]
fn ws_021_mark_unread_and_read_round_trip() {
    let store = Store::open_in_memory().unwrap();
    let project = sample_project();
    store.insert_project(&project).unwrap();
    let w = sample_workspace("unread", "unread");
    store.upsert_workspace(&w).unwrap();
    store.set_unread(&w.id, true).unwrap();
    assert!(store.get_workspace(&w.id).unwrap().unwrap().unread);
    store.set_unread(&w.id, false).unwrap();
    assert!(!store.get_workspace(&w.id).unwrap().unwrap().unread);
}

#[test]
fn ws_021_agent_finish_marks_inactive_workspace_unread() {
    let store = Store::open_in_memory().unwrap();
    let project = sample_project();
    store.insert_project(&project).unwrap();
    let active = sample_workspace("active", "active");
    let inactive = sample_workspace("inactive", "inactive");
    store.upsert_workspace(&active).unwrap();
    store.upsert_workspace(&inactive).unwrap();
    let mut model = SidebarModel::new(
        &[project],
        &[active.clone(), inactive.clone()],
        Some(active.id.clone()),
        BTreeMap::new(),
    );
    model.on_agent_finished(&store, &inactive.id).unwrap();
    model.on_agent_finished(&store, &active.id).unwrap();
    assert!(store.get_workspace(&inactive.id).unwrap().unwrap().unread);
    assert!(!store.get_workspace(&active.id).unwrap().unwrap().unread);
}

#[test]
fn ui_010_sidebar_create_switch_remove_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let init = sorcar_git::test_repo::hermetic_git()
        .args(["init", "-b", "main"])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(init.status.success());
    let config = sorcar_git::test_repo::hermetic_git()
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "core.autocrlf=false",
            "commit",
            "--allow-empty",
            "-m",
            "initial",
        ])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(config.status.success());
    let store = Store::open_in_memory().unwrap();
    let actions = WorkspaceActions::new(&store);
    let registered = actions.register_project(&repo, ProjectKind::Repo).unwrap();
    let options = CreateOptions {
        name: "sidebar-task".into(),
        branch: Some("sidebar-task".into()),
        base: Some("main".into()),
        default_base: None,
        branch_prefix: None,
        worktrees_dir: PathBuf::from("../worktrees"),
    };
    let created = actions.create(&registered.project, options).unwrap();
    actions.switch(&created.id).unwrap();
    assert_eq!(
        store.get_active_workspace_id().unwrap(),
        Some(created.id.clone())
    );
    actions
        .remove(&created.id, RemoveOptions::default())
        .unwrap();
    assert!(store.get_workspace(&created.id).unwrap().is_none());
}

fn sample_project() -> sorcar_core::Project {
    sorcar_core::Project {
        id: sorcar_core::ProjectId("repo:test".into()),
        name: "test".into(),
        root: PathBuf::from("/tmp/test"),
        kind: ProjectKind::Repo,
        default_base: None,
    }
}
fn sample_workspace(id: &str, name: &str) -> sorcar_core::Workspace {
    sorcar_core::Workspace {
        id: WorkspaceId(id.into()),
        project_id: sorcar_core::ProjectId("repo:test".into()),
        name: name.into(),
        name_pinned: false,
        branch: Some(name.into()),
        path: PathBuf::from("/tmp/test").join(name),
        is_main: false,
        missing: false,
        unread: false,
        so_owner: None,
    }
}
#[test]
fn ui_012_failure_reuses_and_success_dismisses() {
    let mut t = Toasts::default();
    let a = t.failure("git", "failed");
    assert_eq!(a, t.failure("git", "again"));
    assert_eq!(t.items().count(), 1);
    t.success("git");
    assert_eq!(t.items().count(), 0);
}
#[test]
fn ui_012_notification_obeys_focus_and_mute() {
    assert!(should_post_os_notification(false, false));
    assert!(!should_post_os_notification(true, false));
    assert!(!should_post_os_notification(false, true));
}
#[test]
fn ui_013_term_font_requires_both_and_folds_diacritics() {
    let e = SettingsSearchEntry {
        title: "Terminal Font Size".into(),
        description: None,
        keywords: vec![],
    };
    assert!(score("term font", &e) > 0);
    assert_eq!(fold("thème"), "theme");
    assert!(matches(
        "thème",
        &SettingsSearchEntry {
            title: "Theme".into(),
            ..Default::default()
        }
    ));
}
#[test]
fn ui_013_all_words_fallback_matches_single_entry_below_phrase_hits() {
    let localized = entry(
        "GitHub Copilot 用量",
        None,
        &["github", "copilot", "用量", "usage"],
    );
    assert_eq!(score("GitHub Copilot usage", &localized), 100);
    let whole = entry("xx github copilot usage xx", None, &[]);
    assert_eq!(score("GitHub Copilot usage", &whole), 600);
    assert_eq!(score("github balance", &entry("a", None, &["github"])), 0);
    assert_eq!(score("github balance", &entry("b", None, &["balance"])), 0);
}
#[test]
fn ui_013_short_tokens_require_words_and_long_tokens_allow_prefixes() {
    assert_eq!(score("on us", &entry("Optional", None, &["status bar"])), 0);
    assert_eq!(score("a us", &entry("Optional", None, &["status bar"])), 0);
    assert_eq!(score("credits ai", &entry("AI credits", None, &[])), 100);
    assert_eq!(
        score("github copil", &entry("Copilot", None, &["github"])),
        100
    );
    assert_eq!(score("github copil", &entry("Copilot", None, &[])), 0);
    assert_eq!(score("version 12", &entry("Version", None, &["1234"])), 0);
    assert_eq!(
        score("version 123", &entry("Version", None, &["1234"])),
        100
    );
}
#[test]
fn ui_013_word_splitting_handles_punctuation_whitespace_and_scripts() {
    for (query, title, keywords, expected) in [
        ("ai-credits", "AI credits", vec![], 100),
        ("don't", "Don T settings", vec![], 100),
        ("Claude　使用量", "Claude 使用量", vec![], 100),
        ("Claude\t使用量", "Claude 使用量", vec![], 100),
        ("İD lookup", "Lookup", vec!["id"], 100),
        ("ai额度", "AI", vec!["额度"], 100),
        ("アカウント残高 x", "アカウント残高", vec!["x"], 100),
        ("lımit x", "Limit", vec!["x"], 100),
        ("café x", "Cafe", vec!["x"], 100),
        ("αlpha x", "Alpha", vec![], 0),
    ] {
        assert_eq!(
            score(query, &entry(title, None, &keywords)),
            expected,
            "{query}"
        );
    }
}
#[test]
fn ui_013_diacritic_folding_keeps_kana_and_hangul_distinct() {
    let turkish = entry(
        "GitHub Copilot kullanımı",
        Some("Yapay zekâ kredileri bu bilgisayarda okunur."),
        &["Yapay zekâ kredileri"],
    );
    assert_eq!(score("yapay zeka kredileri", &turkish), 450);
    assert_eq!(score("kredileri zeka yapay", &turkish), 100);
    assert_eq!(
        score("imlec opakligi", &entry("İmleç Opaklığı", None, &[])),
        700
    );
    assert_eq!(score("KULLANIMI", &turkish), 600);
    assert_eq!(score("github copilot kullanimi", &turkish), 700);
    for (q, t, want) in [
        ("credits", "Crédits IA", 650),
        ("configuracion", "Configuración", 700),
        ("uber", "Über Orca", 650),
        ("acoes", "Ações rápidas", 650),
        ("еще", "Показать ещё", 600),
        ("café", "cafe\u{301}", 700),
        ("cafe\u{301}", "café", 700),
        ("パス", "バス", 0),
        ("회의", "회의록", 650),
        ("하", "한", 0),
    ] {
        assert_eq!(score(q, &entry(t, None, &[])), want, "{q}");
    }
}
#[test]
fn ui_013_mutated_entry_uses_current_fields() {
    let mut e = entry("Yapay zekâ", None, &["kredileri"]);
    assert_eq!(score("yapay zeka", &e), 700);
    assert_eq!(score("kredileri zeka", &e), 100);
    e.title = "Güncellemeler".into();
    e.keywords = vec!["destek".into()];
    assert_eq!(score("yapay zeka", &e), 0);
    assert_eq!(score("guncellemeler destek", &e), 100);
}
#[test]
fn ui_013_combining_marks_and_variation_selectors_stay_attached() {
    assert_eq!(score("漢\u{fe00}", &entry("漢", None, &["仮\u{fe00}"])), 0);
    assert_eq!(
        score("漢\u{fe00}ai", &entry("漢", None, &["仮\u{fe00}", "ai"])),
        0
    );
    assert_eq!(
        score("漢\u{fe00}ai", &entry("漢\u{fe00}", None, &["ai"])),
        100
    );
    assert_eq!(
        score("e\u{301}额度", &entry("e\u{301}", None, &["额度"])),
        100
    );
}
#[test]
fn ui_013_fallback_caps_eight_distinct_words_but_phrase_does_not() {
    let e = entry(
        "t",
        None,
        &[
            "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india",
        ],
    );
    assert_eq!(
        score("alpha bravo charlie delta echo foxtrot golf hotel", &e),
        100
    );
    assert_eq!(
        score(
            "alpha bravo charlie delta echo foxtrot golf hotel india",
            &e
        ),
        0
    );
    assert_eq!(score("usage usage", &entry("x", None, &["usage"])), 100);
    let sentence = "one two three four five six seven eight nine ten eleven twelve";
    assert_eq!(score(sentence, &entry("x", Some(sentence), &[])), 500);
}
#[test]
fn ui_014_system_dark_resolves_dark_palettes() {
    let p = resolve(ThemeMode::System, Appearance::Dark);
    let d = resolve(ThemeMode::Dark, Appearance::Dark);
    assert_eq!(p, d);
    assert_eq!(p.terminal, d.terminal);
}
#[test]
fn ui_014_invalid_custom_color_keeps_default() {
    assert_eq!(validated_color("var(--x)", 0x123456), 0x123456);
    assert_eq!(validated_color("#abcdef", 0), 0xabcdef);
    assert_eq!(validated_theme_color("var(--theme)", "#010203"), "#010203");
}
#[test]
fn ui_014_fixed_color_policy_matches_orca_cases() {
    let rejected = [
        "CanvasText",
        "canvas",
        " Field ",
        "WindowText",
        "AccentColor",
        "nocolor",
        "currentColor",
        "inherit",
        "REVERT-LAYER",
        "-webkit-link",
        "light-dark(#fff, #000)",
        "var(--background)",
        "calc(1px)",
        "rgb()",
        "srgb",
        "shorter",
        "rgb(1)",
        "rgb(1, 2)",
        "oklch(0.5)",
        "oklch(0.5, 0.1, 120)",
        "rgb(,,,1,,,)",
        "rgb(1///2)",
        "rgb(1. 2 3)",
        "rgb(1 2 3 4)",
        "rgb(1, 2%, 3)",
        "hsl(120, 50, 50)",
        "rgb(1+2+3)",
        "rgb(10deg5 2 3)",
        "none",
        "red blue",
        "rgb(red)",
        "rgb(10deg 2 3)",
        "rgb(1, 2, none)",
        "lab(50 20deg 3)",
        "color(srgb)",
        "color(srgb 1)",
        "color(1 srgb 2 3)",
        "color-mix(red)",
        "color-mix(in srgb)",
        "color-mix(in srgb, red)",
        "color-mix(in srgb, red, blue, green)",
        "color-mix(in srgb, red -5%, blue)",
        "color-mix(in srgb, red 120%, blue)",
        "color-mix(in srgb, red 10% 20%, blue)",
        "color-mix(in srgb, #ffffff 8%, srgb)",
        "color-mix(in srgb shorter hue, red, blue)",
        "color-mix(in srgb, red 0%, blue 0%)",
        "rgb(1px 2 3)",
        "rgb(1 2 3))",
        "#ff",
        ", #fff",
    ];
    for value in rejected {
        assert!(!is_paintable_theme_color_value(value), "{value}");
    }
    let accepted = [
        "#0A0A0A",
        "RebeccaPurple",
        "oklch(0.5 0.1 120deg)",
        "rgb(10 20 30 / 50%)",
        "lab(50 20 -30)",
        "transparent",
        "rgb(1e2, 20, 30)",
        "hsl(120, 50%, 50%, 0.3)",
        "rgb(10%, 20%, 30%)",
        "hsl(120 50 50)",
        "rgb(1 2 3/50%)",
        "color-mix(in srgb, red 0%, blue)",
        "color(display-p3 1 0.5 0)",
        "color(display-p3-linear 1 0.5 0 / 50%)",
        "color-mix(in srgb, 30% red, blue)",
        "rgb(none none none)",
        "color-mix(in srgb, red, blue)",
        "color-mix(in oklab, #fff 8%, #000)",
        "color-mix(in oklch longer hue, color-mix(in srgb, red 50%, #00f) 50%, white)",
    ];
    for value in accepted {
        assert!(is_paintable_theme_color_value(value), "{value}");
    }
}
#[test]
fn ui_017_zero_accounts_offers_import_and_add() {
    let m = OnboardingModel::new(true, 0);
    assert!(m.actions.iter().any(|a| a == "Import scan"));
    assert!(m.actions.iter().any(|a| a == "Add account"));
    assert!(m.disabled_reason().is_some());
}
#[test]
fn ui_017_missing_so_disables_actions() {
    assert!(OnboardingModel::new(false, 2).disabled_reason().is_some());
}
#[test]
fn ui_017_probe_finds_so_in_path() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join(if cfg!(windows) { "so.exe" } else { "so" });
    std::fs::write(&p, b"x").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert_eq!(probe_so_binary(d.path().as_os_str()), Some(p));
}

fn entry(title: &str, description: Option<&str>, keywords: &[&str]) -> SettingsSearchEntry {
    SettingsSearchEntry {
        title: title.into(),
        description: description.map(str::to_owned),
        keywords: keywords.iter().map(|s| (*s).into()).collect(),
    }
}
