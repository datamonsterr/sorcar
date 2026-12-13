use super::*;
#[test]
fn ui_006_linux_defaults_use_ctrl_and_have_no_conflicts() {
    let k = Keymap::default_for(Platform::Linux);
    for (a, s) in [
        (Action::NewTerminal, "Ctrl+T"),
        (Action::CloseTab, "Ctrl+W"),
        (Action::GoToFile, "Ctrl+P"),
        (Action::CommandPalette, "Ctrl+K"),
        (Action::Save, "Ctrl+S"),
        (Action::NewWorkspace, "Ctrl+N"),
    ] {
        let c = Chord::parse(s, Platform::Linux).unwrap();
        assert_eq!(k.lookup(&c, Context::Global), Some(a));
    }
    for i in 1..=9 {
        let c = Chord::parse(&format!("Ctrl+{i}"), Platform::Linux).unwrap();
        assert_eq!(
            k.lookup(&c, Context::Global),
            Some(Action::SelectWorkspace(i))
        );
    }
    assert!(k.conflicts().is_empty());
}
#[test]
fn ui_006_macos_defaults_use_cmd() {
    let k = Keymap::default_for(Platform::Mac);
    assert_eq!(
        k.lookup(
            &Chord::parse("Cmd+T", Platform::Mac).unwrap(),
            Context::Global
        ),
        Some(Action::NewTerminal)
    );
}
#[test]
fn ui_007_bom_override_binds_new_terminal() {
    let mut k = Keymap::default_for(Platform::Linux);
    k.load_overrides("\u{feff}[{\"key\":\"ctrl+alt+t\",\"command\":\"newTerminal\"}]")
        .unwrap();
    assert_eq!(
        k.lookup(
            &Chord::parse("Ctrl+Alt+T", Platform::Linux).unwrap(),
            Context::Global
        ),
        Some(Action::NewTerminal)
    );
}
#[test]
fn ui_007_empty_command_unbinds_default() {
    let mut k = Keymap::default_for(Platform::Linux);
    k.load_overrides("[{\"key\":\"Ctrl+T\",\"command\":\"\"}]")
        .unwrap();
    assert_eq!(
        k.lookup(
            &Chord::parse("Ctrl+T", Platform::Linux).unwrap(),
            Context::Global
        ),
        None
    );
}
#[test]
fn ui_007_literal_keys_parse_and_ambiguous_comma_names_line() {
    assert_eq!(Chord::parse("Mod++K", Platform::Linux).unwrap().key, "K");
    assert_eq!(
        Chord::parse("Ctrl+,", Platform::Linux).unwrap().key,
        "Comma"
    );
    assert!(
        Keymap::default_for(Platform::Linux)
            .load_overrides("[\n {\"key\":\"Mod+K,\",\"command\":\"newTerminal\"}\n]")
            .unwrap_err()
            .to_string()
            .contains("line 1")
    );
}
#[test]
fn ui_007_literal_plus_binding_normalizes_like_orca() {
    assert_eq!(Chord::parse("Mod++", Platform::Linux).unwrap().key, "Plus");
    assert_eq!(
        Chord::parse("Ctrl + Shift + +", Platform::Linux)
            .unwrap()
            .key,
        "Plus"
    );
}
#[test]
fn ui_007_literal_comma_lists_normalize_each_chord() {
    let parsed = ["Ctrl+,", "Mod++, Mod+ ,, Ctrl+Shift+,", "Mod+K"]
        .iter()
        .map(|binding| {
            binding
                .split(", ")
                .map(|part| {
                    Chord::parse(part, Platform::Linux).map(|chord| chord.format(Platform::Linux))
                })
                .collect::<Result<Vec<_>, _>>()
        })
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(
        parsed,
        vec![
            vec!["Ctrl+Comma"],
            vec!["Ctrl+Plus", "Ctrl+Comma", "Ctrl+Shift+Comma"],
            vec!["Ctrl+K"]
        ]
    );
}
#[test]
fn ui_007_lenient_mod_plus_k_typo_loads_as_mod_k() {
    assert_eq!(Chord::parse("Mod++K", Platform::Linux).unwrap().key, "K");
    assert!(Chord::parse("Mod+K+,", Platform::Linux).is_err());
}
#[test]
fn ui_007_gpui_syntax_uses_hyphenated_modifiers() {
    let c = Chord::parse("Ctrl+Shift+D", Platform::Linux).unwrap();
    assert_eq!(to_gpui_keystroke_string(&c), "ctrl-shift-d");
}
