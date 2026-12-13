//! Window-free source control and diff view models.

use std::path::Path;
use std::sync::Arc;

use crate::model::files::TreeWatcher;
use sorcar_core::error::Result;
use sorcar_git::actions::{PrimaryAction, PrimaryActionInput, primary_action};
use sorcar_git::commit::CommitResult;
use sorcar_git::diff::{
    DiffContent, DiffKind, DiffLineKind, DiffModel, DiffOptions, DiffScope, NavigationCursor,
    build_diff_model, read_diff_content,
};
use sorcar_git::runner::Git;
use sorcar_git::stage;
use sorcar_git::status::{
    GitStatus, GitStatusEntry, StatusArea, read_status, sort_status_entries, status_label,
};

#[cfg(test)]
#[path = "source_control/tests.rs"]
mod tests;

/// Section containing a source-control row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeSection {
    /// Unresolved conflicts.
    Conflicts,
    /// Changes already in the index.
    Staged,
    /// Worktree changes, including untracked files.
    Changes,
}

/// One source-control file row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRow {
    /// Repository relative path.
    pub path: String,
    /// One-letter Git status.
    pub label: char,
    /// Index/worktree area.
    pub area: StatusArea,
    /// Display grouping.
    pub section: ChangeSection,
}

/// Branch header fields displayed by source control.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BranchHeader {
    /// Short current branch name.
    pub name: Option<String>,
    /// Configured or effective upstream.
    pub upstream: Option<String>,
    /// Commits ahead of upstream.
    pub ahead: usize,
    /// Commits behind upstream.
    pub behind: usize,
}

/// Counts for the source-control sections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ChangeCounts {
    /// Conflict paths.
    pub conflicts: usize,
    /// Staged paths.
    pub staged: usize,
    /// Worktree paths, including untracked.
    pub changes: usize,
}

/// Source-control panel state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceControlModel {
    /// All rows in display grouping order.
    pub rows: Vec<ChangeRow>,
    /// Section counts.
    pub counts: ChangeCounts,
    /// Branch header.
    pub branch: BranchHeader,
    /// Primary suggested action.
    pub primary_action: PrimaryAction,
    /// Selected path, if any.
    pub selected_path: Option<String>,
    /// Current commit message field.
    pub commit_message: String,
}

impl SourceControlModel {
    /// Build panel state from a Git status snapshot.
    pub fn from_status(status: &GitStatus) -> Self {
        let mut entries = status.entries.clone();
        sort_status_entries(&mut entries);
        let mut rows = Vec::with_capacity(entries.len());
        for entry in entries {
            let section = if entry.conflict_kind.is_some() {
                ChangeSection::Conflicts
            } else if entry.area == StatusArea::Staged {
                ChangeSection::Staged
            } else {
                ChangeSection::Changes
            };
            rows.push(row_from_entry(entry, section));
        }
        let counts = rows
            .iter()
            .fold(ChangeCounts::default(), |mut counts, row| {
                match row.section {
                    ChangeSection::Conflicts => counts.conflicts += 1,
                    ChangeSection::Staged => counts.staged += 1,
                    ChangeSection::Changes => counts.changes += 1,
                }
                counts
            });
        let branch = BranchHeader {
            name: status
                .branch
                .branch
                .as_deref()
                .map(|name| name.strip_prefix("refs/heads/").unwrap_or(name).to_owned()),
            upstream: status.branch.upstream_name.clone(),
            ahead: status.branch.ahead.unwrap_or(0),
            behind: status.branch.behind.unwrap_or(0),
        };
        let primary_action = primary_action(PrimaryActionInput {
            staged: counts.staged,
            has_unstaged: counts.changes > 0 || counts.conflicts > 0,
            ahead: branch.ahead,
            behind: branch.behind,
            has_upstream: branch.upstream.is_some(),
        });
        Self {
            rows,
            counts,
            branch,
            primary_action,
            selected_path: None,
            commit_message: String::new(),
        }
    }

    /// Select a row by repository relative path; returns false if absent.
    pub fn select(&mut self, path: impl Into<String>) -> bool {
        let path = path.into();
        if self.rows.iter().any(|row| row.path == path) {
            self.selected_path = Some(path);
            true
        } else {
            false
        }
    }

    /// Whether the commit action is currently available.
    pub fn can_commit(&self) -> bool {
        !self.commit_message.trim().is_empty() && self.counts.staged > 0
    }
}

fn row_from_entry(entry: GitStatusEntry, section: ChangeSection) -> ChangeRow {
    ChangeRow {
        label: status_label(entry.status),
        path: entry.path,
        area: entry.area,
        section,
    }
}

/// Git operations needed by the source-control panel.
pub trait GitOps: Send + Sync {
    /// Stage selected repository-relative paths.
    fn stage(&self, paths: &[String]) -> Result<()>;
    /// Unstage selected repository-relative paths.
    fn unstage(&self, paths: &[String]) -> Result<()>;
    /// Discard a worktree change.
    fn discard(&self, path: &str) -> Result<()>;
    /// Commit staged changes.
    fn commit(&self, message: &str) -> Result<CommitResult>;
    /// Read current status.
    fn status(&self) -> Result<GitStatus>;
    /// Read the content underlying a file diff.
    fn file_diff(&self, path: &str, staged: bool) -> Result<DiffContent>;
}

/// `GitOps` implementation backed by the Git CLI.
#[derive(Debug, Clone)]
pub struct CliGitOps {
    git: Git,
}

impl CliGitOps {
    /// Creates a Git provider for a workspace directory.
    pub fn for_path(path: impl AsRef<Path>) -> Self {
        Self::new(Git::new(path.as_ref()))
    }

    /// Create CLI operations rooted at a repository or worktree directory.
    pub fn new(git: Git) -> Self {
        Self { git }
    }
}

impl GitOps for CliGitOps {
    fn stage(&self, paths: &[String]) -> Result<()> {
        stage::stage(&self.git, &paths.iter().map(Path::new).collect::<Vec<_>>())
    }
    fn unstage(&self, paths: &[String]) -> Result<()> {
        stage::unstage(&self.git, &paths.iter().map(Path::new).collect::<Vec<_>>())
    }
    fn discard(&self, path: &str) -> Result<()> {
        stage::discard(&self.git, path)
    }
    fn commit(&self, message: &str) -> Result<CommitResult> {
        sorcar_git::commit::commit(&self.git, message)
    }
    fn status(&self) -> Result<GitStatus> {
        Ok(read_status(&self.git, 0)?)
    }
    fn file_diff(&self, path: &str, staged: bool) -> Result<DiffContent> {
        read_diff_content(
            &self.git,
            path,
            if staged {
                DiffScope::Staged
            } else {
                DiffScope::Unstaged
            },
        )
    }
}

/// Stateful source-control controller with refresh-after-mutation operations.
#[derive(Clone)]
pub struct SourceControlController {
    /// Current panel snapshot.
    pub model: SourceControlModel,
    ops: Arc<dyn GitOps>,
}

impl SourceControlController {
    /// Construct from an initial status and operation provider.
    pub fn new(status: GitStatus, ops: Arc<dyn GitOps>) -> Self {
        Self {
            model: SourceControlModel::from_status(&status),
            ops,
        }
    }

    /// Stage one visible row and refresh the panel.
    pub fn stage_row(&mut self, path: &str) -> Result<()> {
        self.mutate_stage(vec![path.to_owned()])
    }

    /// Unstage one visible row and refresh the panel.
    pub fn unstage_row(&mut self, path: &str) -> Result<()> {
        self.mutate_unstage(vec![path.to_owned()])
    }

    /// Stage every row in the Changes section and refresh the panel.
    pub fn stage_all(&mut self) -> Result<()> {
        self.mutate_stage(
            self.model
                .rows
                .iter()
                .filter(|row| row.section == ChangeSection::Changes)
                .map(|row| row.path.clone())
                .collect(),
        )
    }

    /// Unstage every staged row and refresh the panel.
    pub fn unstage_all(&mut self) -> Result<()> {
        self.mutate_unstage(
            self.model
                .rows
                .iter()
                .filter(|row| row.section == ChangeSection::Staged)
                .map(|row| row.path.clone())
                .collect(),
        )
    }

    /// Commit staged rows and refresh the panel, clearing the field on success.
    pub fn commit(&mut self) -> Result<CommitResult> {
        let result = self.ops.commit(&self.model.commit_message)?;
        self.model.commit_message.clear();
        self.refresh()?;
        Ok(result)
    }

    fn mutate_stage(&mut self, paths: Vec<String>) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        self.ops.stage(&paths)?;
        self.refresh()
    }

    fn mutate_unstage(&mut self, paths: Vec<String>) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        self.ops.unstage(&paths)?;
        self.refresh()
    }

    /// Refreshes the snapshot while retaining the selected path and draft.
    pub fn refresh(&mut self) -> Result<()> {
        let selected = self.model.selected_path.clone();
        let message = self.model.commit_message.clone();
        self.model = SourceControlModel::from_status(&self.ops.status()?);
        self.model.commit_message = message;
        if let Some(path) = selected {
            self.model.select(path);
        }
        Ok(())
    }
}

/// Render mode for a diff view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffViewMode {
    /// Paired original and modified columns.
    SideBySide,
    /// Unified line sequence.
    Inline,
}

/// Render-ready diff row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderDiffRow {
    /// Original-side line number.
    pub original_line_no: Option<usize>,
    /// Modified-side line number.
    pub modified_line_no: Option<usize>,
    /// Color/semantic kind.
    pub kind: DiffLineKind,
    /// Text for the rendered row.
    pub text: String,
    /// Side associated with an inline row, absent for paired rows.
    pub side: Option<DiffSideKind>,
}

/// Side associated with an inline diff row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffSideKind {
    /// Original content.
    Original,
    /// Modified content.
    Modified,
}

/// Window-free diff presentation model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffViewModel {
    /// Display title.
    pub title: String,
    /// Render-ready rows in the selected mode.
    pub rows: Vec<RenderDiffRow>,
    /// Binary placeholder, when contents are binary.
    pub binary_placeholder: Option<String>,
    /// Hunk navigation cursor.
    pub cursor: NavigationCursor,
    /// Number of hunks.
    pub hunk_count: usize,
}

impl DiffViewModel {
    /// Adapt a Git diff model into rows for the selected mode.
    pub fn from_model(model: &DiffModel, mode: DiffViewMode, kind: DiffKind) -> Self {
        let rows = if kind == DiffKind::Binary {
            Vec::new()
        } else {
            match mode {
                DiffViewMode::Inline => model
                    .inline_rows
                    .iter()
                    .map(|line| RenderDiffRow {
                        original_line_no: line.original_line_no,
                        modified_line_no: line.modified_line_no,
                        kind: line.kind,
                        text: line.text.clone(),
                        side: None,
                    })
                    .collect(),
                DiffViewMode::SideBySide => model
                    .side_by_side_rows
                    .iter()
                    .map(|row| {
                        let left = row.original.as_ref();
                        let right = row.modified.as_ref();
                        RenderDiffRow {
                            original_line_no: left.and_then(|cell| cell.line_no),
                            modified_line_no: right.and_then(|cell| cell.line_no),
                            kind: right.map_or_else(
                                || left.map_or(DiffLineKind::Context, |cell| cell.kind),
                                |cell| cell.kind,
                            ),
                            text: match (left, right) {
                                (Some(left), Some(right)) if left.kind == right.kind => {
                                    format!("{}  │  {}", left.text, right.text)
                                }
                                (Some(left), Some(right)) => {
                                    format!("{}  │  {}", left.text, right.text)
                                }
                                (Some(left), None) => left.text.clone(),
                                (None, Some(right)) => right.text.clone(),
                                (None, None) => String::new(),
                            },
                            side: None,
                        }
                    })
                    .collect(),
            }
        };
        Self {
            title: model.title.clone(),
            rows,
            binary_placeholder: (kind == DiffKind::Binary)
                .then(|| "Binary file cannot be displayed as text".to_owned()),
            cursor: NavigationCursor::default(),
            hunk_count: model.hunks.len(),
        }
    }

    /// Build a view directly from file contents returned by Git.
    pub fn from_content(path: &str, content: &DiffContent, mode: DiffViewMode) -> Self {
        let model = build_diff_model(
            path,
            &content.original,
            &content.modified,
            DiffOptions::default(),
        );
        Self::from_model(&model, mode, content.kind)
    }

    /// Select the next changed hunk.
    pub fn next_hunk(&mut self) -> Option<usize> {
        self.cursor.next_change(self.hunk_count)
    }

    /// Select the previous changed hunk.
    pub fn previous_hunk(&mut self) -> Option<usize> {
        self.cursor.prev_change(self.hunk_count)
    }
}

/// Debounced status-refresh scheduler and stale-result guard.
#[derive(Debug, Clone)]
pub struct StatusRefresher {
    debounce_ms: u64,
    due_at: Option<u64>,
    generation: u64,
    applied_generation: u64,
    mutation_epoch: u64,
    latest: Option<GitStatus>,
}

impl StatusRefresher {
    /// Create a refresher with a debounce interval in milliseconds.
    pub fn new(debounce_ms: u64) -> Self {
        Self {
            debounce_ms,
            due_at: None,
            generation: 0,
            applied_generation: 0,
            mutation_epoch: 0,
            latest: None,
        }
    }

    /// Record a file-change notification at a caller-supplied monotonic millisecond time.
    pub fn notify_changed(&mut self) {
        self.notify_changed_at(monotonic_millis());
    }

    /// Record a notification at a supplied monotonic millisecond time.
    pub fn notify_changed_at(&mut self, now: u64) {
        self.due_at = Some(now.saturating_add(self.debounce_ms));
    }

    /// Poll the workspace tree, schedule a debounced refresh for file changes, and return a
    /// refresh token if one is due. Git's metadata directory is excluded by `TreeWatcher`.
    pub fn tick(&mut self, watcher: &mut TreeWatcher, now: u64) -> Option<RefreshToken> {
        if watcher.poll().is_ok_and(|diff| {
            !diff.added.is_empty() || !diff.removed.is_empty() || !diff.modified.is_empty()
        }) {
            self.notify_changed_at(now);
        }
        self.poll_due(now)
    }

    /// Return a refresh token when the debounce deadline has elapsed.
    pub fn poll_due(&mut self, now: u64) -> Option<RefreshToken> {
        if self.due_at.is_some_and(|due| now >= due) {
            self.due_at = None;
            self.generation = self.generation.wrapping_add(1);
            return Some(RefreshToken {
                generation: self.generation,
                mutation_epoch: self.mutation_epoch,
            });
        }
        None
    }

    /// Mark a Git mutation complete and apply its authoritative status snapshot.
    pub fn mutation_completed(&mut self, status: GitStatus) {
        self.mutation_epoch = self.mutation_epoch.wrapping_add(1);
        self.latest = Some(status);
    }

    /// Apply a refresh result unless it began before the latest mutation.
    pub fn apply(&mut self, status: GitStatus, token: RefreshToken) -> bool {
        if token.mutation_epoch < self.mutation_epoch || token.generation < self.applied_generation
        {
            return false;
        }
        self.applied_generation = token.generation;
        self.latest = Some(status);
        true
    }

    /// Most recently accepted status snapshot.
    pub fn latest(&self) -> Option<&GitStatus> {
        self.latest.as_ref()
    }
}

fn monotonic_millis() -> u64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<Instant> = OnceLock::new();
    u64::try_from(START.get_or_init(Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Identity captured when a status refresh starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefreshToken {
    /// Monotonic refresh generation.
    pub generation: u64,
    /// Mutation epoch observed at refresh start.
    pub mutation_epoch: u64,
}
