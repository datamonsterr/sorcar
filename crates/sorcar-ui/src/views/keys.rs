//! GPUI action declarations and keymap conversion.
use crate::model::keymap::{self, Action, Context, Keymap, Platform};
use gpui::{KeyBinding, actions};

actions!(
    sorcar,
    [
        /// Opens a terminal tab.
        NewTerminal,
        /// Closes the active tab.
        CloseTab,
        /// Opens the quick-open file picker.
        GoToFile,
        /// Toggles the command palette.
        CommandPalette,
        /// Saves the active editor tab.
        Save,
        /// Opens the new workspace prompt.
        NewWorkspace,
        /// Selects workspace 1.
        SelectWorkspace1,
        /// Selects workspace 2.
        SelectWorkspace2,
        /// Selects workspace 3.
        SelectWorkspace3,
        /// Selects workspace 4.
        SelectWorkspace4,
        /// Selects workspace 5.
        SelectWorkspace5,
        /// Selects workspace 6.
        SelectWorkspace6,
        /// Selects workspace 7.
        SelectWorkspace7,
        /// Selects workspace 8.
        SelectWorkspace8,
        /// Selects workspace 9.
        SelectWorkspace9,
        /// Splits the active pane to the right.
        SplitRight,
        /// Splits the active pane downward.
        SplitDown,
        /// Focuses the next pane.
        FocusNextPane,
        /// Focuses the previous pane.
        FocusPrevPane,
        /// Reopens the most recently closed tab.
        ReopenClosedTab,
        /// Toggles the workspace sidebar.
        ToggleLeftSidebar,
        /// Toggles the explorer sidebar.
        ToggleRightSidebar,
        /// Activates the next workspace.
        NextWorkspace,
        /// Activates the previous workspace.
        PrevWorkspace,
        /// Opens find in editor.
        Find,
        /// Opens find and replace in editor.
        Replace,
        /// Undoes the last edit.
        Undo,
        /// Redoes the last undone edit.
        Redo,
        /// Increases UI zoom level.
        ZoomIn,
        /// Decreases UI zoom level.
        ZoomOut,
        /// Resets UI zoom level to 100%.
        ZoomReset,
    ]
);

/// All shell keymap actions exposed in the command palette.
pub fn palette_actions() -> Vec<Action> {
    vec![
        Action::NewTerminal,
        Action::CloseTab,
        Action::GoToFile,
        Action::CommandPalette,
        Action::Save,
        Action::NewWorkspace,
        Action::SplitRight,
        Action::SplitDown,
        Action::FocusNextPane,
        Action::FocusPrevPane,
        Action::ReopenClosedTab,
        Action::ToggleLeftSidebar,
        Action::ToggleRightSidebar,
        Action::NextWorkspace,
        Action::PrevWorkspace,
        Action::ZoomIn,
        Action::ZoomOut,
        Action::ZoomReset,
        Action::NewChat,
        Action::OpenBoard,
        Action::OpenSettings,
        Action::OpenAgents,
        Action::OpenTimeline,
        Action::ToggleAutoTimeline,
    ]
}

/// Converts model defaults for the current platform to GPUI key bindings.
pub fn bindings() -> Vec<KeyBinding> {
    bindings_for(Platform::current())
}

/// Converts shell and editor defaults for the current platform to GPUI key bindings.
pub fn all_bindings() -> Vec<KeyBinding> {
    let platform = Platform::current();
    let mut all = bindings_for(platform);
    all.extend(crate::views::editor::key_bindings(platform));
    all
}

/// Converts model defaults for a specific platform to GPUI key bindings.
pub fn bindings_for(platform: Platform) -> Vec<KeyBinding> {
    let keymap = Keymap::default_for(platform);
    let specs: &[(Action, &str, Context)] = &[
        (Action::NewTerminal, "Mod+T", Context::Global),
        (Action::CloseTab, "Mod+W", Context::Global),
        (Action::GoToFile, "Mod+P", Context::Global),
        (Action::CommandPalette, "Mod+K", Context::Global),
        (Action::Save, "Mod+S", Context::Global),
        (Action::NewWorkspace, "Mod+N", Context::Global),
        (Action::SelectWorkspace(1), "Mod+1", Context::Global),
        (Action::SelectWorkspace(2), "Mod+2", Context::Global),
        (Action::SelectWorkspace(3), "Mod+3", Context::Global),
        (Action::SelectWorkspace(4), "Mod+4", Context::Global),
        (Action::SelectWorkspace(5), "Mod+5", Context::Global),
        (Action::SelectWorkspace(6), "Mod+6", Context::Global),
        (Action::SelectWorkspace(7), "Mod+7", Context::Global),
        (Action::SelectWorkspace(8), "Mod+8", Context::Global),
        (Action::SelectWorkspace(9), "Mod+9", Context::Global),
        (Action::SplitRight, "Mod+D", Context::Terminal),
        (Action::SplitDown, "Mod+Shift+D", Context::Terminal),
        (Action::FocusNextPane, "Mod+BracketRight", Context::Terminal),
        (Action::FocusPrevPane, "Mod+BracketLeft", Context::Terminal),
        (Action::ReopenClosedTab, "Mod+Shift+T", Context::Global),
        (Action::ToggleLeftSidebar, "Mod+B", Context::Global),
        (Action::ToggleRightSidebar, "Mod+L", Context::Global),
        (
            Action::NextWorkspace,
            "Mod+Shift+ArrowDown",
            Context::Global,
        ),
        (Action::PrevWorkspace, "Mod+Shift+ArrowUp", Context::Global),
        (Action::Find, "Mod+F", Context::Global),
        (Action::Replace, "Mod+H", Context::Global),
        (Action::Undo, "Mod+Z", Context::Global),
        (Action::Redo, "Mod+Shift+Z", Context::Global),
        (Action::ZoomIn, "Mod+=", Context::Global),
        (Action::ZoomOut, "Mod+-", Context::Global),
        (Action::ZoomReset, "Mod+0", Context::Global),
    ];

    let mut result = Vec::new();
    for (action, chord_str, ctx) in specs {
        let Ok(parsed) = keymap::Chord::parse(chord_str, keymap.platform()) else {
            continue;
        };
        if keymap.lookup(&parsed, *ctx).as_ref() != Some(action) {
            continue;
        }
        let stroke = keymap::to_gpui_keystroke_string(&parsed);
        push_binding(&mut result, action, &stroke);

        // GPUI uses "down"/"up" for real arrow keystrokes while model::keymap produces
        // "arrowdown"/"arrowup". Bind both so both real OS events and model chords match.
        if let Some(gpui_arrow) = stroke
            .strip_suffix("arrowdown")
            .map(|prefix| format!("{prefix}down"))
            .or_else(|| {
                stroke
                    .strip_suffix("arrowup")
                    .map(|prefix| format!("{prefix}up"))
            })
        {
            push_binding(&mut result, action, &gpui_arrow);
        }
    }
    result
}

fn push_binding(out: &mut Vec<KeyBinding>, action: &Action, stroke: &str) {
    let stroke: &'static str = Box::leak(stroke.to_owned().into_boxed_str());
    let shell_ctx = Some("Shell");
    // Ctrl+D in a focused terminal must pass \x04 to the PTY instead of splitting a pane (UI-008).
    let non_terminal_ctx = Some("Shell && !Terminal");
    let binding = match action {
        Action::NewTerminal => KeyBinding::new(stroke, NewTerminal, shell_ctx),
        Action::CloseTab => KeyBinding::new(stroke, CloseTab, shell_ctx),
        Action::GoToFile => KeyBinding::new(stroke, GoToFile, shell_ctx),
        Action::CommandPalette => KeyBinding::new(stroke, CommandPalette, shell_ctx),
        Action::Save => KeyBinding::new(stroke, Save, shell_ctx),
        Action::NewWorkspace => KeyBinding::new(stroke, NewWorkspace, shell_ctx),
        Action::SelectWorkspace(1) => KeyBinding::new(stroke, SelectWorkspace1, shell_ctx),
        Action::SelectWorkspace(2) => KeyBinding::new(stroke, SelectWorkspace2, shell_ctx),
        Action::SelectWorkspace(3) => KeyBinding::new(stroke, SelectWorkspace3, shell_ctx),
        Action::SelectWorkspace(4) => KeyBinding::new(stroke, SelectWorkspace4, shell_ctx),
        Action::SelectWorkspace(5) => KeyBinding::new(stroke, SelectWorkspace5, shell_ctx),
        Action::SelectWorkspace(6) => KeyBinding::new(stroke, SelectWorkspace6, shell_ctx),
        Action::SelectWorkspace(7) => KeyBinding::new(stroke, SelectWorkspace7, shell_ctx),
        Action::SelectWorkspace(8) => KeyBinding::new(stroke, SelectWorkspace8, shell_ctx),
        Action::SelectWorkspace(9) => KeyBinding::new(stroke, SelectWorkspace9, shell_ctx),
        Action::SplitRight => KeyBinding::new(stroke, SplitRight, non_terminal_ctx),
        Action::SplitDown => KeyBinding::new(stroke, SplitDown, shell_ctx),
        Action::FocusNextPane => KeyBinding::new(stroke, FocusNextPane, shell_ctx),
        Action::FocusPrevPane => KeyBinding::new(stroke, FocusPrevPane, shell_ctx),
        Action::ReopenClosedTab => KeyBinding::new(stroke, ReopenClosedTab, shell_ctx),
        Action::ToggleLeftSidebar => KeyBinding::new(stroke, ToggleLeftSidebar, shell_ctx),
        Action::ToggleRightSidebar => KeyBinding::new(stroke, ToggleRightSidebar, shell_ctx),
        Action::NextWorkspace => KeyBinding::new(stroke, NextWorkspace, shell_ctx),
        Action::PrevWorkspace => KeyBinding::new(stroke, PrevWorkspace, shell_ctx),
        Action::Find => KeyBinding::new(stroke, Find, shell_ctx),
        Action::Replace => KeyBinding::new(stroke, Replace, shell_ctx),
        Action::Undo => KeyBinding::new(stroke, Undo, shell_ctx),
        Action::Redo => KeyBinding::new(stroke, Redo, shell_ctx),
        Action::ZoomIn => KeyBinding::new(stroke, ZoomIn, shell_ctx),
        Action::ZoomOut => KeyBinding::new(stroke, ZoomOut, shell_ctx),
        Action::ZoomReset => KeyBinding::new(stroke, ZoomReset, shell_ctx),
        Action::SelectWorkspace(_)
        | Action::NewChat
        | Action::OpenBoard
        | Action::OpenSettings
        | Action::OpenAgents
        | Action::OpenTimeline
        | Action::ToggleAutoTimeline => {
            return;
        }
    };
    out.push(binding);
}
