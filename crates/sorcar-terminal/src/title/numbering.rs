//! Stable ordinal numbering for colliding plain-shell terminal tab titles.

use std::collections::{BTreeSet, HashMap};

use super::{TitleInputs, extract_folder_title, resolve_title, resolves_to_plain_shell_folder};

#[derive(Clone, Debug)]
struct NumberedEntry {
    base_key: String,
    display_base: String,
    ordinal: usize,
    active_plain_shell: bool,
}

/// Assigns stable ordinals (`"orca"`, `"orca · 2"`, `"orca · 3"`, ...) for duplicate base titles.
///
/// Closing a tab never renumbers remaining tabs. Newly registered tabs reuse the lowest free
/// positive ordinal in their base-title group (matching Orca's `getNextTerminalOrdinal` rule),
/// and suffixes only appear while at least two active plain-shell tabs share the same base title.
#[derive(Clone, Debug, Default)]
pub struct TitleNumbering {
    entries: HashMap<String, NumberedEntry>,
}

impl TitleNumbering {
    /// Creates an empty title numbering tracker.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers (or updates) a plain-shell tab `id` with `base_title` and returns its display label.
    ///
    /// If `id` is already registered with the same case-folded base title, its ordinal is preserved.
    pub fn assign(&mut self, id: impl Into<String>, base_title: &str) -> String {
        let id = id.into();
        let trimmed = base_title.trim();
        let base_key = trimmed.to_lowercase();
        if base_key.is_empty() {
            self.entries.remove(&id);
            return String::new();
        }
        self.upsert_plain_shell(&id, &base_key, trimmed, true);
        self.label(&id).unwrap_or_else(|| trimmed.to_owned())
    }

    /// Resolves `inputs` for tab `id`, applying stable disambiguation when it falls back to its
    /// plain-shell folder title and preserving its reserved ordinal across transient commands.
    pub fn resolve_tab(&mut self, id: impl Into<String>, inputs: &TitleInputs) -> String {
        let id = id.into();
        if let Some(folder) = resolves_to_plain_shell_folder(inputs) {
            let base_key = folder.to_lowercase();
            self.upsert_plain_shell(&id, &base_key, &folder, true);
            return self.label(&id).unwrap_or(folder);
        }

        let folder = extract_folder_title(&inputs.startup_cwd);
        if folder.is_empty() {
            self.entries.remove(&id);
        } else if let Some(existing) = self.entries.get_mut(&id) {
            let base_key = folder.to_lowercase();
            if existing.base_key == base_key {
                folder.clone_into(&mut existing.display_base);
                existing.active_plain_shell = false;
            } else {
                self.entries.remove(&id);
            }
        }
        resolve_title(inputs)
    }

    /// Removes tab `id`, freeing its ordinal for future tabs without renumbering existing tabs.
    pub fn remove(&mut self, id: &str) -> bool {
        self.entries.remove(id).is_some()
    }

    /// Returns the current display label for a registered plain-shell tab `id`.
    pub fn label(&self, id: &str) -> Option<String> {
        let entry = self.entries.get(id)?;
        let active_count = self
            .entries
            .values()
            .filter(|other| other.active_plain_shell && other.base_key == entry.base_key)
            .count();
        if entry.active_plain_shell && active_count >= 2 && entry.ordinal >= 2 {
            Some(format!("{} \u{00B7} {}", entry.display_base, entry.ordinal))
        } else {
            Some(entry.display_base.clone())
        }
    }

    /// Returns the stable 1-based ordinal assigned to `id`, if registered.
    pub fn ordinal(&self, id: &str) -> Option<usize> {
        self.entries.get(id).map(|entry| entry.ordinal)
    }

    fn upsert_plain_shell(
        &mut self,
        id: &str,
        base_key: &str,
        display_base: &str,
        active_plain_shell: bool,
    ) {
        if let Some(existing) = self.entries.get_mut(id)
            && existing.base_key == base_key
        {
            display_base.clone_into(&mut existing.display_base);
            existing.active_plain_shell = active_plain_shell;
            return;
        }
        self.entries.remove(id);
        let ordinal = self.lowest_free_ordinal(base_key);
        self.entries.insert(
            id.to_owned(),
            NumberedEntry {
                base_key: base_key.to_owned(),
                display_base: display_base.to_owned(),
                ordinal,
                active_plain_shell,
            },
        );
    }

    fn lowest_free_ordinal(&self, base_key: &str) -> usize {
        let used: BTreeSet<usize> = self
            .entries
            .values()
            .filter(|entry| entry.base_key == base_key)
            .map(|entry| entry.ordinal)
            .collect();
        let mut next = 1usize;
        while used.contains(&next) {
            next += 1;
        }
        next
    }
}

/// Parses `"Terminal N"` into `Some(N)` when `N >= 1`.
pub fn parse_terminal_default_ordinal(default_title: &str) -> Option<usize> {
    let rest = default_title.trim().strip_prefix("Terminal ")?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let ordinal = rest.parse::<usize>().ok()?;
    (ordinal >= 1).then_some(ordinal)
}

/// Parses a plain-shell folder label (`"orca"`) or disambiguated label (`"orca · 2"`).
///
/// Returns `(matches, ordinal)`.
pub fn parse_plain_shell_folder_label_ordinal(
    title: &str,
    folder_title: &str,
) -> (bool, Option<usize>) {
    let trimmed = title.trim();
    let folder = folder_title.trim();
    if trimmed.is_empty() || folder.is_empty() {
        return (false, None);
    }
    let trimmed_lower = trimmed.to_lowercase();
    let folder_lower = folder.to_lowercase();
    if trimmed_lower == folder_lower {
        return (true, None);
    }
    let prefix = format!("{folder_lower} \u{00B7} ");
    let Some(rest) = trimmed_lower.strip_prefix(&prefix) else {
        return (false, None);
    };
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return (false, None);
    }
    match rest.parse::<usize>() {
        Ok(ordinal) if ordinal >= 2 => (true, Some(ordinal)),
        _ => (false, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell_inputs(cwd: &str, osc: &str) -> TitleInputs {
        TitleInputs {
            osc_title: Some(osc.to_owned()),
            startup_cwd: cwd.to_owned(),
            ..Default::default()
        }
    }

    #[test]
    fn term_012_numbering_assigns_and_preserves_ordinals_across_close_and_reopen() {
        let mut numbering = TitleNumbering::new();
        assert_eq!(numbering.assign("t1", "orca"), "orca");
        assert_eq!(numbering.assign("t2", "orca"), "orca · 2");
        assert_eq!(numbering.assign("t3", "orca"), "orca · 3");
        assert_eq!(numbering.label("t1").as_deref(), Some("orca"));
        assert_eq!(numbering.label("t2").as_deref(), Some("orca · 2"));
        assert_eq!(numbering.label("t3").as_deref(), Some("orca · 3"));

        // Closing the second does not renumber the third.
        assert!(numbering.remove("t2"));
        assert_eq!(numbering.label("t1").as_deref(), Some("orca"));
        assert_eq!(numbering.label("t3").as_deref(), Some("orca · 3"));

        // Opening a fourth reuses the lowest free ordinal (2).
        assert_eq!(numbering.assign("t4", "orca"), "orca · 2");
        assert_eq!(numbering.label("t3").as_deref(), Some("orca · 3"));

        // Closing down to a single tab drops the suffix completely.
        assert!(numbering.remove("t1"));
        assert!(numbering.remove("t4"));
        assert_eq!(numbering.label("t3").as_deref(), Some("orca"));

        // Adding another tab brings collision back; t3 keeps ordinal 3 while the new tab gets 1.
        assert_eq!(numbering.assign("t5", "orca"), "orca");
        assert_eq!(numbering.label("t3").as_deref(), Some("orca · 3"));
    }

    #[test]
    fn term_012_numbering_separates_folders_and_ignores_commands_or_renames() {
        let mut numbering = TitleNumbering::new();
        let cwd_orca = "/Users/dev/code/orca";
        let cwd_web = "/Users/dev/code/orca/apps/web";

        assert_eq!(
            numbering.resolve_tab("t1", &shell_inputs(cwd_orca, "Terminal 1")),
            "orca"
        );
        assert_eq!(
            numbering.resolve_tab(
                "t2",
                &TitleInputs {
                    user_rename: Some("orca".to_owned()),
                    startup_cwd: cwd_orca.to_owned(),
                    ..Default::default()
                }
            ),
            "orca"
        );
        // t2 has a custom rename, so t1 is the only plain-shell "orca" tab and gets no suffix.
        assert_eq!(numbering.label("t1").as_deref(), Some("orca"));

        // A third tab in plain-shell "orca" collides with t1 and takes ordinal 2 (t2 did not claim one).
        assert_eq!(
            numbering.resolve_tab("t3", &shell_inputs(cwd_orca, "zsh")),
            "orca · 2"
        );
        // Different folder gets its own group without collision.
        assert_eq!(
            numbering.resolve_tab("t4", &shell_inputs(cwd_web, "Terminal 3")),
            "web"
        );

        // Running a command in t3 overrides its title, and returning to bare shell restores its ordinal.
        assert_eq!(
            numbering.resolve_tab("t3", &shell_inputs(cwd_orca, "pnpm dev")),
            "pnpm dev"
        );
        assert_eq!(
            numbering.resolve_tab("t3", &shell_inputs(cwd_orca, "-bash")),
            "orca · 2"
        );

        // Removing t1 leaves t2 (renamed) and t3 (plain-shell), so t3 drops suffix to "orca".
        assert!(numbering.remove("t1"));
        assert_eq!(numbering.label("t3").as_deref(), Some("orca"));
    }

    #[test]
    fn term_012_parses_ordinals_from_default_and_disambiguated_titles() {
        assert_eq!(parse_terminal_default_ordinal("Terminal 1"), Some(1));
        assert_eq!(parse_terminal_default_ordinal("Terminal 12"), Some(12));
        assert_eq!(parse_terminal_default_ordinal("Terminal 0"), None);
        assert_eq!(parse_terminal_default_ordinal("Terminal"), None);

        assert_eq!(
            parse_plain_shell_folder_label_ordinal("orca", "orca"),
            (true, None)
        );
        assert_eq!(
            parse_plain_shell_folder_label_ordinal("Orca · 2", "orca"),
            (true, Some(2))
        );
        assert_eq!(
            parse_plain_shell_folder_label_ordinal("orca · 1", "orca"),
            (false, None)
        );
        assert_eq!(
            parse_plain_shell_folder_label_ordinal("web", "orca"),
            (false, None)
        );
    }
}
