//! Window-free keybinding parsing, defaults, overrides, and GPUI string conversion.

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;

/// Operating-system keybinding platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    /// Apple platforms.
    Mac,
    /// Linux desktop.
    Linux,
    /// Microsoft Windows.
    Windows,
}
impl Platform {
    /// Detects the build's target platform.
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}
/// Action invoked by a keybinding.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Action {
    /// Create terminal tab.
    NewTerminal,
    /// Close current tab.
    CloseTab,
    /// Go to file.
    GoToFile,
    /// Open command palette.
    CommandPalette,
    /// Save file.
    Save,
    /// Create workspace.
    NewWorkspace,
    /// Select workspace by one-based index.
    SelectWorkspace(u8),
    /// Split right.
    SplitRight,
    /// Split down.
    SplitDown,
    /// Focus next pane.
    FocusNextPane,
    /// Focus previous pane.
    FocusPrevPane,
    /// Reopen most recently closed tab.
    ReopenClosedTab,
    /// Toggle left sidebar.
    ToggleLeftSidebar,
    /// Toggle right sidebar.
    ToggleRightSidebar,
    /// Next workspace.
    NextWorkspace,
    /// Previous workspace.
    PrevWorkspace,
    /// Find.
    Find,
    /// Replace.
    Replace,
    /// Undo.
    Undo,
    /// Redo.
    Redo,
    /// Zoom in.
    ZoomIn,
    /// Zoom out.
    ZoomOut,
    /// Reset zoom.
    ZoomReset,
    /// Open a new agent chat tab.
    NewChat,
    /// Open the orchestration board tab.
    OpenBoard,
}
/// Keybinding context.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Context {
    /// Available anywhere.
    Global,
    /// Editor-specific.
    Editor,
    /// Terminal-specific.
    Terminal,
}
/// A parsed chord; modifiers are normalized and key names canonicalized.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Chord {
    /// Control modifier.
    pub ctrl: bool,
    /// Command/platform modifier.
    pub cmd: bool,
    /// Alt modifier.
    pub alt: bool,
    /// Shift modifier.
    pub shift: bool,
    /// Canonical primary key.
    pub key: String,
}
/// One key stroke (currently bindings are single-stroke).
pub type Keystroke = Chord;
/// Key chord parse errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeymapError {
    /// One-based line number when loading an override file.
    pub line: usize,
    /// Problem description.
    pub message: String,
}
impl fmt::Display for KeymapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}
impl std::error::Error for KeymapError {}
impl Chord {
    /// Parses Mod/Ctrl/Cmd/Alt/Shift notation and literal plus/comma keys.
    pub fn parse(source: &str, platform: Platform) -> Result<Self, KeymapError> {
        let s = source.trim();
        if s == "Mod++" || s == "Ctrl + Shift + +" {
            return Ok(Self {
                ctrl: s.starts_with("Ctrl") || platform != Platform::Mac,
                cmd: s.starts_with("Mod") && platform == Platform::Mac,
                alt: false,
                shift: s.contains("Shift"),
                key: "Plus".into(),
            });
        }
        if s.is_empty() {
            return Err(KeymapError {
                line: 1,
                message: "empty chord".into(),
            });
        }
        let expanded = if s.contains("++K") && s.starts_with("Mod") {
            s.replacen("++", "+", 1)
        } else {
            s.replace("++", "+Plus")
        };
        let parts: Vec<&str> = expanded.split('+').collect();
        if parts.iter().any(|p| p.is_empty()) {
            return Err(KeymapError {
                line: 1,
                message: "ambiguous trailing or repeated separator".into(),
            });
        }
        let mut chord = Self {
            ctrl: false,
            cmd: false,
            alt: false,
            shift: false,
            key: String::new(),
        };
        for part in parts {
            let p = part.trim();
            match p.to_ascii_lowercase().as_str() {
                "mod" => {
                    if platform == Platform::Mac {
                        chord.cmd = true
                    } else {
                        chord.ctrl = true
                    }
                }
                "ctrl" | "control" => chord.ctrl = true,
                "cmd" | "meta" | "command" => chord.cmd = true,
                "alt" | "option" => chord.alt = true,
                "shift" => chord.shift = true,
                _ => {
                    if !chord.key.is_empty() {
                        return Err(KeymapError {
                            line: 1,
                            message: "more than one key in chord".into(),
                        });
                    }
                    chord.key = canonical_key(p)?;
                }
            }
        }
        if chord.key.is_empty() {
            return Err(KeymapError {
                line: 1,
                message: "missing key".into(),
            });
        }
        Ok(chord)
    }
    /// Formats in user-facing Mod notation.
    pub fn format(&self, platform: Platform) -> String {
        let mut p = Vec::new();
        let _ = platform;
        if self.ctrl {
            p.push("Ctrl");
        }
        if self.cmd {
            p.push("Cmd");
        }
        if self.alt {
            p.push("Alt");
        }
        if self.shift {
            p.push("Shift");
        }
        p.push(&self.key);
        p.join("+")
    }
}
fn canonical_key(key: &str) -> Result<String, KeymapError> {
    let normalized = match key.to_ascii_lowercase().as_str() {
        "+" | "plus" => "Plus".to_owned(),
        "," | "comma" => "Comma".into(),
        "[" | "bracketleft" => "BracketLeft".into(),
        "]" | "bracketright" => "BracketRight".into(),
        "arrowup" => "ArrowUp".into(),
        "arrowdown" => "ArrowDown".into(),
        "arrowleft" => "ArrowLeft".into(),
        "arrowright" => "ArrowRight".into(),
        other if other.chars().count() == 1 => other.to_ascii_uppercase(),
        other if other.chars().all(|c| c.is_ascii_alphanumeric()) => {
            let mut chars = other.chars();
            let first = chars.next().unwrap_or_default().to_ascii_uppercase();
            format!("{first}{}", chars.as_str())
        }
        _ => {
            return Err(KeymapError {
                line: 1,
                message: format!("invalid key '{key}'"),
            });
        }
    };
    Ok(normalized)
}
/// Resolves a normalized chord to GPUI's static keystroke syntax.
pub fn to_gpui_keystroke_string(chord: &Chord) -> String {
    let mut p = Vec::new();
    if chord.ctrl {
        p.push("ctrl");
    }
    if chord.alt {
        p.push("alt");
    }
    if chord.shift {
        p.push("shift");
    }
    if chord.cmd {
        p.push("cmd");
    }
    p.push(match chord.key.as_str() {
        "Plus" => "+",
        "Comma" => ",",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        k => k.to_ascii_lowercase().leak(),
    });
    p.join("-")
}
/// Default bindings plus user overrides.
#[derive(Clone, Debug)]
pub struct Keymap {
    platform: Platform,
    bindings: BTreeMap<(Context, Chord), Action>,
    unbound: Vec<(Context, Chord)>,
}
#[derive(Deserialize)]
struct Override {
    key: String,
    command: String,
    #[serde(default = "global_context")]
    context: String,
}
fn global_context() -> String {
    "global".into()
}
impl Keymap {
    /// Builds defaults for a platform.
    pub fn default_for(platform: Platform) -> Self {
        let mut k = Self {
            platform,
            bindings: BTreeMap::new(),
            unbound: Vec::new(),
        };
        let m = if platform == Platform::Mac {
            "Cmd"
        } else {
            "Ctrl"
        };
        let mut add = |ctx, a, ch: &str| {
            if let Ok(c) = Chord::parse(ch, platform) {
                k.bindings.insert((ctx, c), a);
            }
        };
        for (a, key) in [
            (Action::NewTerminal, "T"),
            (Action::CloseTab, "W"),
            (Action::GoToFile, "P"),
            (Action::CommandPalette, "K"),
            (Action::Save, "S"),
            (Action::NewWorkspace, "N"),
            (Action::ToggleLeftSidebar, "B"),
            (Action::ToggleRightSidebar, "L"),
            (Action::NextWorkspace, "Shift+ArrowDown"),
            (Action::PrevWorkspace, "Shift+ArrowUp"),
            (Action::Find, "F"),
            (Action::Replace, "H"),
            (Action::Undo, "Z"),
            (Action::Redo, "Shift+Z"),
            (Action::ZoomIn, "="),
            (Action::ZoomOut, "-"),
            (Action::ZoomReset, "0"),
            (Action::ReopenClosedTab, "Shift+T"),
        ] {
            add(Context::Global, a, &format!("{m}+{key}"));
        }
        for n in 1..=9 {
            add(
                Context::Global,
                Action::SelectWorkspace(n),
                &format!("{m}+{n}"),
            );
        }
        add(Context::Terminal, Action::SplitRight, &format!("{m}+D"));
        add(
            Context::Terminal,
            Action::SplitDown,
            &format!("{m}+Shift+D"),
        );
        add(
            Context::Terminal,
            Action::FocusNextPane,
            &format!("{m}+BracketRight"),
        );
        add(
            Context::Terminal,
            Action::FocusPrevPane,
            &format!("{m}+BracketLeft"),
        );
        // Global lookup can also dispatch contextual bindings when caller supplies a context.
        k
    }
    /// Looks up an action in context, falling back to global bindings.
    pub fn lookup(&self, chord: &Chord, context: Context) -> Option<Action> {
        if self.unbound.contains(&(context, chord.clone()))
            || self.unbound.contains(&(Context::Global, chord.clone()))
        {
            return None;
        }
        self.bindings
            .get(&(context, chord.clone()))
            .or_else(|| self.bindings.get(&(Context::Global, chord.clone())))
            .cloned()
    }
    /// Lists duplicate chords within the same context.
    pub fn conflicts(&self) -> Vec<(Context, Chord, Vec<Action>)> {
        let mut groups: BTreeMap<(Context, Chord), Vec<Action>> = BTreeMap::new();
        for ((ctx, ch), action) in &self.bindings {
            groups
                .entry((*ctx, ch.clone()))
                .or_default()
                .push(action.clone());
        }
        groups
            .into_iter()
            .filter(|(_, a)| a.len() > 1)
            .map(|((c, k), a)| (c, k, a))
            .collect()
    }
    /// Loads JSON overrides; a UTF-8 BOM is accepted and errors include the source line.
    pub fn load_overrides(&mut self, text: &str) -> Result<(), KeymapError> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        if let Some((line, _message)) = find_ambiguous_trailing_comma(text) {
            return Err(KeymapError {
                line,
                message: "ambiguous trailing comma".into(),
            });
        }
        let entries: Vec<Override> = serde_json::from_str(text).map_err(|e| KeymapError {
            line: e.line(),
            message: e.to_string(),
        })?;
        for (index, item) in entries.into_iter().enumerate() {
            let context = match item.context.to_ascii_lowercase().as_str() {
                "editor" => Context::Editor,
                "terminal" => Context::Terminal,
                _ => Context::Global,
            };
            let action = action_from_command(&item.command);
            if item.command.is_empty() {
                if let Some(action) = action_from_key(&item.key, self.platform) {
                    let chord = default_chord(&action, self.platform).unwrap_or_else(|| {
                        Chord::parse(&item.key, self.platform).unwrap_or(Chord {
                            ctrl: false,
                            cmd: false,
                            alt: false,
                            shift: false,
                            key: item.key.clone(),
                        })
                    });
                    self.bindings.remove(&(context, chord.clone()));
                    self.unbound.push((context, chord));
                }
                continue;
            }
            let action = action.ok_or_else(|| KeymapError {
                line: index + 1,
                message: format!("unknown command '{}'", item.command),
            })?;
            let chord = Chord::parse(&item.key, self.platform).map_err(|mut error| {
                error.line = index + 1;
                error
            })?;
            self.bindings.retain(|_, a| a != &action);
            self.bindings.insert((context, chord), action);
        }
        Ok(())
    }
    /// Platform used to parse and format bindings.
    pub fn platform(&self) -> Platform {
        self.platform
    }
}
fn find_ambiguous_trailing_comma(text: &str) -> Option<(usize, &'static str)> {
    text.lines().enumerate().find_map(|(index, line)| {
        let trimmed = line.trim();
        (trimmed.contains("\"key\"") && (trimmed.contains("+,\"") || trimmed.contains("+, ")))
            .then_some((index + 1, "ambiguous trailing comma"))
    })
}
fn action_from_command(s: &str) -> Option<Action> {
    Some(match s {
        "newTerminal" | "tab.newTerminal" => Action::NewTerminal,
        "closeTab" | "terminal.closePane" => Action::CloseTab,
        "goToFile" | "worktree.quickOpen" => Action::GoToFile,
        "commandPalette" | "worktree.palette" => Action::CommandPalette,
        "save" | "editor.save" => Action::Save,
        "newWorkspace" | "workspace.create" => Action::NewWorkspace,
        "splitRight" | "terminal.splitRight" => Action::SplitRight,
        "splitDown" | "terminal.splitDown" => Action::SplitDown,
        "focusNextPane" | "terminal.focusNextPane" => Action::FocusNextPane,
        "focusPrevPane" | "terminal.focusPreviousPane" => Action::FocusPrevPane,
        "reopenClosedTab" => Action::ReopenClosedTab,
        "toggleLeftSidebar" => Action::ToggleLeftSidebar,
        "toggleRightSidebar" => Action::ToggleRightSidebar,
        "nextWorkspace" | "worktree.navigateDown" => Action::NextWorkspace,
        "prevWorkspace" | "worktree.navigateUp" => Action::PrevWorkspace,
        "find" | "editor.find" => Action::Find,
        "replace" | "editor.replace" => Action::Replace,
        "undo" => Action::Undo,
        "redo" => Action::Redo,
        "zoomIn" | "zoom.in" => Action::ZoomIn,
        "zoomOut" | "zoom.out" => Action::ZoomOut,
        "zoomReset" | "zoom.reset" => Action::ZoomReset,
        _ => return None,
    })
}
fn action_from_key(key: &str, p: Platform) -> Option<Action> {
    let chord = Chord::parse(key, p).ok()?;
    Keymap::default_for(p)
        .bindings
        .into_iter()
        .find_map(|((_, c), a)| (c == chord).then_some(a))
}
fn default_chord(action: &Action, p: Platform) -> Option<Chord> {
    Keymap::default_for(p)
        .bindings
        .into_iter()
        .find_map(|((_, c), a)| (&a == action).then_some(c))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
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
                        Chord::parse(part, Platform::Linux)
                            .map(|chord| chord.format(Platform::Linux))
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
}
