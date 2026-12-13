//! Command and workspace palette ranking.
use crate::model::keymap::{Action, Keymap, Platform};
/// Palette entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteItem {
    /// An action available from the keymap.
    Command {
        /// Action to dispatch.
        action: Action,
        /// Human readable command name.
        label: String,
        /// Key chord for the selected platform, if bound.
        chord: Option<String>,
    },
    /// A recently used workspace.
    Workspace {
        /// Stable workspace identifier.
        id: sorcar_core::WorkspaceId,
        /// Workspace display name.
        name: String,
    },
    /// Offered when a query does not match a workspace.
    CreateWorkspace(String),
}
/// Builds palette rows with fuzzy subsequence ranking.
pub fn search(
    query: &str,
    actions: &[Action],
    keymap: &Keymap,
    platform: Platform,
    recent: &[sorcar_core::Workspace],
) -> Vec<PaletteItem> {
    let q = query.to_lowercase();
    let mut rows: Vec<(i64, usize, PaletteItem)> = Vec::new();
    for (i, w) in recent.iter().enumerate() {
        let s = w.name.to_lowercase();
        if q.is_empty() || fuzzy(&q, &s).is_some() {
            rows.push((
                fuzzy(&q, &s).unwrap_or(0) + 1000,
                i,
                PaletteItem::Workspace {
                    id: w.id.clone(),
                    name: w.name.clone(),
                },
            ));
        }
    }
    for (i, a) in actions.iter().enumerate() {
        let label = action_label(a);
        let score = fuzzy(&q, &label.to_lowercase());
        if q.is_empty() || score.is_some() {
            let chord = default_chord(a, keymap, platform);
            rows.push((
                score.unwrap_or(0),
                recent.len() + i,
                PaletteItem::Command {
                    action: a.clone(),
                    label,
                    chord,
                },
            ));
        }
    }
    if !q.is_empty()
        && !recent
            .iter()
            .any(|w| fuzzy(&q, &w.name.to_lowercase()).is_some())
    {
        rows.push((0, usize::MAX, PaletteItem::CreateWorkspace(query.into())));
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    rows.into_iter().map(|x| x.2).collect()
}
fn fuzzy(q: &str, s: &str) -> Option<i64> {
    let mut pos = 0usize;
    let mut score = 0i64;
    for c in q.chars() {
        let found = s[pos..].find(c)? + pos;
        score += 10 - (found.saturating_sub(pos) as i64);
        pos = found + c.len_utf8();
    }
    Some(score)
}
fn action_label(a: &Action) -> String {
    match a {
        Action::NewTerminal => "New Terminal",
        Action::CloseTab => "Close Tab",
        Action::GoToFile => "Go to File",
        Action::CommandPalette => "Command Palette",
        Action::Save => "Save",
        Action::NewWorkspace => "New Workspace",
        Action::SelectWorkspace(n) => return format!("Select Workspace {n}"),
        Action::SplitRight => "Split Right",
        Action::SplitDown => "Split Down",
        Action::FocusNextPane => "Next Pane",
        Action::FocusPrevPane => "Previous Pane",
        Action::ReopenClosedTab => "Reopen Closed Tab",
        Action::ToggleLeftSidebar => "Toggle Left Sidebar",
        Action::ToggleRightSidebar => "Toggle Right Sidebar",
        Action::NextWorkspace => "Next Workspace",
        Action::PrevWorkspace => "Previous Workspace",
        Action::Find => "Find",
        Action::Replace => "Replace",
        Action::Undo => "Undo",
        Action::Redo => "Redo",
        Action::ZoomIn => "Zoom In",
        Action::ZoomOut => "Zoom Out",
        Action::ZoomReset => "Reset Zoom",
        Action::NewChat => "New Chat",
        Action::OpenBoard => "Orchestration Board",
        Action::OpenSettings => "Settings…",
        Action::OpenAgents => "Agents",
        Action::OpenTimeline => "Timeline",
        Action::ToggleAutoTimeline => "Toggle automatic Timeline for multiple workers",
    }
    .into()
}
fn default_chord(a: &Action, keymap: &Keymap, platform: Platform) -> Option<String> {
    use crate::model::keymap::Context;
    let workspace_index = if let Action::SelectWorkspace(index) = a {
        Some(format!("Mod+{index}"))
    } else {
        None
    };
    for key in workspace_index.iter().map(String::as_str).chain([
        "Mod+T",
        "Mod+W",
        "Mod+P",
        "Mod+K",
        "Mod+S",
        "Mod+N",
        "Mod+1",
        "Mod+D",
        "Mod+Shift+D",
        "Mod+BracketRight",
        "Mod+BracketLeft",
        "Mod+Shift+Down",
        "Mod+Shift+Up",
        "Mod+Shift+ArrowDown",
        "Mod+Shift+ArrowUp",
        "Mod+B",
        "Mod+L",
        "Mod+F",
        "Mod+H",
        "Mod+Z",
        "Mod+Shift+Z",
        "Mod+=",
        "Mod+-",
        "Mod+0",
        "Mod+Shift+T",
    ]) {
        if let Ok(chord) = crate::model::keymap::Chord::parse(key, platform)
            && (keymap.lookup(&chord, Context::Global).as_ref() == Some(a)
                || keymap.lookup(&chord, Context::Terminal).as_ref() == Some(a))
        {
            return Some(chord.format(platform));
        }
    }
    None
}
