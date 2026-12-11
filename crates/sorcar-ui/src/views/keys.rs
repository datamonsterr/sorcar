//! GPUI action declarations and keymap conversion.
use crate::model::keymap::{self, Action, Context, Keymap};
use gpui::{KeyBinding, actions};
actions!(
    sorcar,
    [
        /// Splits the active pane to the right.
        SplitRight,
        /// Splits the active pane downward.
        SplitDown,
        /// Closes the active tab.
        CloseTab,
        /// Opens a terminal tab.
        NewTerminal,
        /// Focuses the next pane.
        FocusNextPane,
        /// Focuses the previous pane.
        FocusPrevPane,
        /// Reopens the most recently closed tab.
        ReopenClosedTab,
        /// Activates the next workspace.
        NextWorkspace,
        /// Activates the previous workspace.
        PrevWorkspace,
        /// Toggles the workspace sidebar.
        ToggleLeftSidebar,
        /// Toggles the explorer sidebar.
        ToggleRightSidebar,
        /// Toggles the command palette.
        CommandPalette
    ]
);
/// Converts model defaults to GPUI key bindings.
pub fn bindings() -> Vec<KeyBinding> {
    let keymap = Keymap::default_for(keymap::Platform::current());
    let actions = [
        Action::SplitRight,
        Action::SplitDown,
        Action::CloseTab,
        Action::NewTerminal,
        Action::FocusNextPane,
        Action::FocusPrevPane,
        Action::ReopenClosedTab,
        Action::NextWorkspace,
        Action::PrevWorkspace,
        Action::ToggleLeftSidebar,
        Action::ToggleRightSidebar,
        Action::CommandPalette,
    ];
    let mut result = Vec::new();
    for action in actions {
        let chord = match action {
            Action::SplitRight => "Mod+D",
            Action::SplitDown => "Mod+Shift+D",
            Action::CloseTab => "Mod+W",
            Action::NewTerminal => "Mod+T",
            Action::FocusNextPane => "Mod+BracketRight",
            Action::FocusPrevPane => "Mod+BracketLeft",
            Action::ReopenClosedTab => "Mod+Shift+T",
            Action::NextWorkspace => "Mod+Shift+ArrowDown",
            Action::PrevWorkspace => "Mod+Shift+ArrowUp",
            Action::ToggleLeftSidebar => "Mod+B",
            Action::ToggleRightSidebar => "Mod+L",
            Action::CommandPalette => "Mod+K",
            _ => continue,
        };
        let Ok(parsed) = keymap::Chord::parse(chord, keymap.platform()) else {
            continue;
        };
        let stroke: &'static str =
            Box::leak(keymap::to_gpui_keystroke_string(&parsed).into_boxed_str());
        let binding = match action {
            Action::SplitRight => KeyBinding::new(stroke, SplitRight, Some("Shell")),
            Action::SplitDown => KeyBinding::new(stroke, SplitDown, Some("Shell")),
            Action::CloseTab => KeyBinding::new(stroke, CloseTab, Some("Shell")),
            Action::NewTerminal => KeyBinding::new(stroke, NewTerminal, Some("Shell")),
            Action::FocusNextPane => KeyBinding::new(stroke, FocusNextPane, Some("Shell")),
            Action::FocusPrevPane => KeyBinding::new(stroke, FocusPrevPane, Some("Shell")),
            Action::ReopenClosedTab => KeyBinding::new(stroke, ReopenClosedTab, Some("Shell")),
            Action::NextWorkspace => KeyBinding::new(stroke, NextWorkspace, Some("Shell")),
            Action::PrevWorkspace => KeyBinding::new(stroke, PrevWorkspace, Some("Shell")),
            Action::ToggleLeftSidebar => KeyBinding::new(stroke, ToggleLeftSidebar, Some("Shell")),
            Action::ToggleRightSidebar => {
                KeyBinding::new(stroke, ToggleRightSidebar, Some("Shell"))
            }
            Action::CommandPalette => KeyBinding::new(stroke, CommandPalette, Some("Shell")),
            _ => continue,
        };
        result.push(binding);
    }
    let _ = Context::Global;
    result
}
