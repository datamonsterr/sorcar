use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::buffer::{LineEnding, TextBuffer};

/// Default maximum file size before a document is opened read-only (10 MiB).
pub const DEFAULT_LARGE_FILE_LIMIT: u64 = 10 * 1024 * 1024;

/// Current editor document state relative to disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentState {
    /// Buffer equals the last saved version.
    Clean,
    /// Buffer has unsaved edits.
    Dirty,
    /// Disk differs from the baseline while the buffer has unsaved edits.
    Conflict {
        /// Latest disk text available for comparison or reload.
        disk_text: String,
    },
    /// The file was removed from disk.
    Deleted,
}

/// Result of attempting to open a file.
#[derive(Debug)]
pub enum OpenResult {
    /// The text document was opened.
    Opened(Box<Document>),
    /// The file contains NUL bytes and was not loaded as text.
    Binary {
        /// File size in bytes.
        size: u64,
    },
}

/// Errors produced by editor operations.
#[derive(Debug, thiserror::Error)]
pub enum EditorError {
    /// The selected file contains binary data.
    #[error("Binary file ({size} bytes)")]
    Binary {
        /// File size in bytes.
        size: u64,
    },
    /// File system operation failed.
    #[error("{0}")]
    Io(#[from] io::Error),
    /// The file changed on disk since it was opened or saved.
    #[error("changed on disk")]
    ChangedOnDisk,
    /// The file is read-only due to its size.
    #[error("document is read-only")]
    ReadOnly,
    /// A regular expression was invalid.
    #[error("invalid regex: {0}")]
    Regex(#[from] regex::Error),
}

/// A file-backed text document with a saved baseline.
#[derive(Debug, Clone)]
pub struct Document {
    path: PathBuf,
    buffer: TextBuffer,
    baseline: String,
    line_ending: LineEnding,
    read_only: bool,
    notice: Option<String>,
    conflict_text: Option<String>,
    deleted: bool,
}
impl Document {
    /// Opens a document with the default 10 MiB read-only limit.
    pub fn open(path: impl AsRef<Path>) -> Result<OpenResult, EditorError> {
        Self::open_with_limit(path, DEFAULT_LARGE_FILE_LIMIT)
    }
    /// Opens a document with a configurable read-only size limit.
    pub fn open_with_limit(path: impl AsRef<Path>, limit: u64) -> Result<OpenResult, EditorError> {
        let path = path.as_ref().to_path_buf();
        let bytes = fs::read(&path)?;
        if bytes.contains(&0) {
            return Ok(OpenResult::Binary {
                size: bytes.len() as u64,
            });
        }
        let content = String::from_utf8_lossy(&bytes).into_owned();
        let (line_ending, text) = normalize_line_endings(&content);
        let large = bytes.len() as u64 > limit;
        let notice = large.then(|| format!("Large file opened read-only ({} bytes)", bytes.len()));
        Ok(OpenResult::Opened(Box::new(Self {
            path,
            buffer: TextBuffer::new(text.clone()),
            baseline: text,
            line_ending,
            read_only: large,
            notice,
            conflict_text: None,
            deleted: false,
        })))
    }
    /// Creates a new unsaved document using LF line endings.
    pub fn new(path: impl Into<PathBuf>, text: impl Into<String>) -> Self {
        let text = text.into().replace("\r\n", "\n").replace('\r', "\n");
        Self {
            path: path.into(),
            buffer: TextBuffer::new(text.clone()),
            baseline: text,
            line_ending: LineEnding::Lf,
            read_only: false,
            notice: None,
            conflict_text: None,
            deleted: false,
        }
    }
    /// Returns the document path.
    pub fn path(&self) -> &Path {
        &self.path
    }
    /// Updates the document path after a file rename.
    pub fn set_path(&mut self, path: impl Into<PathBuf>) {
        self.path = path.into();
    }
    /// Returns the editable text buffer.
    pub fn buffer(&self) -> &TextBuffer {
        &self.buffer
    }
    /// Returns a mutable text buffer.
    pub fn buffer_mut(&mut self) -> &mut TextBuffer {
        &mut self.buffer
    }
    /// Returns the file name for the tab title.
    pub fn title(&self) -> &str {
        self.path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
    }
    /// Returns whether this document has unsaved edits.
    pub fn is_dirty(&self) -> bool {
        self.buffer.text() != self.baseline
    }
    /// Returns whether this document is read-only.
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }
    /// Returns the notice associated with this document, if any.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }
    /// Returns the current document state.
    pub fn state(&self) -> DocumentState {
        if self.deleted {
            DocumentState::Deleted
        } else if let Some(text) = &self.conflict_text {
            DocumentState::Conflict {
                disk_text: text.clone(),
            }
        } else if self.is_dirty() {
            DocumentState::Dirty
        } else {
            DocumentState::Clean
        }
    }
    /// Saves explicitly, refusing to overwrite disk content that differs from the baseline.
    pub fn save(&mut self) -> Result<(), EditorError> {
        if self.read_only {
            return Err(EditorError::ReadOnly);
        }
        if self.path.exists() {
            let disk = fs::read(&self.path)?;
            let disk_text = String::from_utf8_lossy(&disk).into_owned();
            let (_, normalized) = normalize_line_endings(&disk_text);
            if normalized != self.baseline && self.is_dirty() {
                return Err(EditorError::ChangedOnDisk);
            }
        }
        let output = self.buffer.text().replace('\n', self.line_ending.as_str());
        fs::write(&self.path, output.as_bytes())?;
        self.baseline = self.buffer.text().to_owned();
        self.conflict_text = None;
        self.deleted = false;
        Ok(())
    }
    /// Applies an observed disk state: reloads clean buffers or records conflicts for dirty ones.
    pub fn check_disk(&mut self, observed: Option<Vec<u8>>) {
        match observed {
            None => {
                self.deleted = true;
                self.conflict_text = None;
            }
            Some(bytes) => {
                let disk = String::from_utf8_lossy(&bytes).into_owned();
                let (ending, normalized) = normalize_line_endings(&disk);
                if normalized == self.baseline {
                    if self.conflict_text.as_deref() == Some(normalized.as_str()) {
                        self.conflict_text = None;
                    }
                    self.deleted = false;
                } else if self.is_dirty() {
                    self.conflict_text = Some(normalized);
                    self.deleted = false;
                } else {
                    self.line_ending = ending;
                    self.buffer = TextBuffer::new(normalized.clone());
                    self.baseline = normalized;
                    self.conflict_text = None;
                    self.deleted = false;
                }
            }
        }
    }
    /// Resolves a conflict by reloading its disk version into the buffer.
    pub fn resolve_reload(&mut self) {
        if let Some(text) = self.conflict_text.take() {
            self.buffer = TextBuffer::new(text.clone());
            self.baseline = text;
            self.line_ending = self
                .path
                .as_path()
                .exists()
                .then(|| fs::read_to_string(&self.path).ok())
                .flatten()
                .map(|disk| normalize_line_endings(&disk).0)
                .unwrap_or(LineEnding::Lf);
        }
        self.deleted = false;
    }
    /// Resolves a conflict by keeping the buffer and accepting current disk content as baseline.
    pub fn resolve_keep(&mut self) {
        if let Some(text) = self.conflict_text.take() {
            self.baseline = text;
        }
        self.deleted = false;
    }
    /// Accepts a watcher snapshot as this document's baseline without changing its buffer.
    pub fn accept_disk_snapshot(&mut self, observed: &[u8]) {
        let (ending, text) = normalize_line_endings(&String::from_utf8_lossy(observed));
        self.baseline = text;
        self.line_ending = ending;
        self.conflict_text = None;
        self.deleted = false;
    }
    /// Returns the buffer and disk versions for conflict comparison.
    pub fn compare_texts(&self) -> Option<(&str, &str)> {
        self.conflict_text
            .as_deref()
            .map(|disk| (self.buffer.text(), disk))
    }
}

fn normalize_line_endings(text: &str) -> (LineEnding, String) {
    let ending = if text.contains("\r\n") {
        LineEnding::CrLf
    } else {
        LineEnding::Lf
    };
    (ending, text.replace("\r\n", "\n").replace('\r', "\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::editor::Position;
    use sorcar_git::{Git, status::read_status};
    fn temp_file(name: &str, content: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        fs::write(&path, content).unwrap();
        (dir, path)
    }
    #[test]
    fn edit_001_open_edit_save_and_reopen_with_git_modified_status() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("README.md");
        fs::write(&path, "hello\n").unwrap();
        let git = Git::new(dir.path());
        git.run(["init"]).unwrap();
        git.run(["add", "README.md"]).unwrap();
        git.run([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-m",
            "initial",
        ])
        .unwrap();
        let mut doc = match Document::open(&path).unwrap() {
            OpenResult::Opened(doc) => doc,
            OpenResult::Binary { .. } => panic!("text expected"),
        };
        assert_eq!(doc.buffer().text(), "hello\n");
        assert_eq!(doc.title(), "README.md");
        doc.buffer_mut().set_cursor(Position { line: 1, col: 0 });
        doc.buffer_mut().insert("world\n");
        doc.save().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), doc.buffer().text());
        assert!(
            read_status(&git, 10)
                .unwrap()
                .entries
                .iter()
                .any(|e| e.path == "README.md")
        );
        drop(doc);
        let reopened = match Document::open(path).unwrap() {
            OpenResult::Opened(doc) => doc,
            _ => panic!("text expected"),
        };
        assert_eq!(reopened.buffer().text(), "hello\nworld\n");
    }
    #[test]
    fn edit_002_dirty_state_changes_after_save() {
        let (_dir, path) = temp_file("a.txt", b"a");
        let mut doc = match Document::open(&path).unwrap() {
            OpenResult::Opened(doc) => doc,
            _ => panic!("text expected"),
        };
        doc.buffer_mut().end();
        doc.buffer_mut().insert("b");
        assert!(doc.is_dirty());
        doc.save().unwrap();
        assert!(!doc.is_dirty());
    }
    #[test]
    fn edit_003_clean_buffer_reloads_when_disk_changes() {
        let (_dir, path) = temp_file("a.txt", b"old");
        let mut doc = match Document::open(&path).unwrap() {
            OpenResult::Opened(doc) => doc,
            _ => panic!("text expected"),
        };
        doc.check_disk(Some(b"new".to_vec()));
        assert_eq!(doc.buffer().text(), "new");
        assert_eq!(doc.state(), DocumentState::Clean);
    }
    #[test]
    fn edit_003_dirty_buffer_conflict_offers_reload_keep_compare() {
        let (_dir, path) = temp_file("a.txt", b"base");
        let mut doc = match Document::open(&path).unwrap() {
            OpenResult::Opened(doc) => doc,
            _ => panic!("text expected"),
        };
        doc.buffer_mut().end();
        doc.buffer_mut().insert(" local");
        doc.check_disk(Some(b"remote".to_vec()));
        assert_eq!(doc.compare_texts(), Some(("base local", "remote")));
        assert!(matches!(doc.state(), DocumentState::Conflict { .. }));
        doc.resolve_keep();
        assert_eq!(doc.buffer().text(), "base local");
        assert!(doc.is_dirty());
        doc.check_disk(Some(b"remote again".to_vec()));
        doc.resolve_reload();
        assert_eq!(doc.buffer().text(), "remote again");
        assert!(!doc.is_dirty());
    }
    #[test]
    fn edit_003_deleted_state_keeps_buffer_content() {
        let (_dir, path) = temp_file("a.txt", b"keep");
        let mut doc = match Document::open(&path).unwrap() {
            OpenResult::Opened(doc) => doc,
            _ => panic!("text expected"),
        };
        doc.check_disk(None);
        assert_eq!(doc.state(), DocumentState::Deleted);
        assert_eq!(doc.buffer().text(), "keep");
    }
    #[test]
    fn edit_004_refuses_save_after_external_disk_change_and_own_save_is_ignored() {
        let (_dir, path) = temp_file("a.txt", b"base");
        let mut doc = match Document::open(&path).unwrap() {
            OpenResult::Opened(doc) => doc,
            _ => panic!("text expected"),
        };
        doc.buffer_mut().end();
        doc.buffer_mut().insert(" local");
        fs::write(&path, "agent write").unwrap();
        assert!(matches!(doc.save(), Err(EditorError::ChangedOnDisk)));
        assert_eq!(fs::read_to_string(&path).unwrap(), "agent write");
        assert!(doc.is_dirty());
        doc.check_disk(Some(b"agent write".to_vec()));
        doc.resolve_keep();
        fs::write(&path, "agent write local").unwrap();
        doc.accept_disk_snapshot(&fs::read(&path).unwrap());
        assert_eq!(doc.state(), DocumentState::Dirty);
    }
    #[test]
    fn edit_005_preserves_crlf_and_new_files_use_lf() {
        let (_dir, path) = temp_file("crlf.txt", b"one\r\ntwo\r\n");
        let mut doc = match Document::open(&path).unwrap() {
            OpenResult::Opened(doc) => doc,
            _ => panic!("text expected"),
        };
        doc.buffer_mut().end();
        doc.buffer_mut().insert("three");
        doc.save().unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"one\r\ntwo\r\nthree");
        let new_path = path.with_file_name("new.txt");
        let mut new_doc = Document::new(&new_path, "a\nb");
        new_doc.save().unwrap();
        assert_eq!(fs::read(&new_path).unwrap(), b"a\nb");
    }
    #[test]
    fn edit_006_binary_is_placeholder_and_large_text_opens_read_only() {
        let (_dir, binary) = temp_file("image.bin", b"a\0b");
        assert!(matches!(
            Document::open(&binary).unwrap(),
            OpenResult::Binary { size: 3 }
        ));
        let (_dir, large) = temp_file("large.txt", b"123456");
        let doc = match Document::open_with_limit(large, 5).unwrap() {
            OpenResult::Opened(doc) => doc,
            _ => panic!("text expected"),
        };
        assert!(doc.is_read_only());
        assert!(doc.notice().is_some());
        assert!(matches!(doc.clone().save(), Err(EditorError::ReadOnly)));
    }
    #[test]
    fn edit_013_finds_and_replaces_plain_occurrences() {
        let mut buffer = TextBuffer::new("foo foo foo");
        assert_eq!(buffer.find("foo").len(), 3);
        assert_eq!(buffer.replace_all("foo", "bar"), 3);
        assert_eq!(buffer.text(), "bar bar bar");
    }
    #[test]
    fn edit_013_regex_replace_expands_capture_groups() {
        let mut buffer = TextBuffer::new("foo");
        assert_eq!(buffer.replace_all_regex("f(o+)", "g$1").unwrap(), 1);
        assert_eq!(buffer.text(), "goo");
    }
    #[test]
    fn edit_014_typing_group_undo_restores_original_and_redo_restores_typed_text() {
        let mut buffer = TextBuffer::new("start");
        buffer.end();
        buffer.insert("a");
        buffer.insert("b");
        buffer.insert("c");
        assert_eq!(buffer.text(), "startabc");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "start");
        assert!(buffer.redo());
        assert_eq!(buffer.text(), "startabc");
    }
}
