//! GPUI acceptance tests for the editor view.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::*;
use gpui::{TestAppContext, VisualTestContext};
use std::fs;

fn make_editor<'a>(
    cx: &'a mut TestAppContext,
    path: &std::path::Path,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    let document = match Document::open(path).expect("document opens") {
        OpenResult::Opened(document) => *document,
        OpenResult::Binary { .. } => panic!("text file expected"),
    };
    cx.add_window_view(|_, cx| EditorView::new(document, cx))
}

#[gpui::test]
fn edit_001_view_types_and_saves(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("temp directory");
    let path = dir.path().join("README.md");
    fs::write(&path, "").expect("file");
    let platform = crate::model::keymap::Platform::current();
    cx.update(|app| app.bind_keys(key_bindings(platform)));
    let (editor, visual) = make_editor(cx, &path);
    let save = if platform == crate::model::keymap::Platform::Mac {
        "cmd-s"
    } else {
        "ctrl-s"
    };
    let handle = editor.read_with(visual, |view, app| view.focus_handle(app));
    visual.update(|window, app| handle.focus(window, app));
    visual.simulate_input("hi");
    visual.simulate_keystrokes(save);
    assert_eq!(fs::read_to_string(path).expect("saved file"), "hi");
    assert!(!editor.read_with(visual, |view, _| view.is_dirty()));
}

#[gpui::test]
fn edit_002_view_dirty_marker_after_typing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("temp directory");
    let path = dir.path().join("README.md");
    fs::write(&path, "read").expect("file");
    let platform = crate::model::keymap::Platform::current();
    cx.update(|app| app.bind_keys(key_bindings(platform)));
    let (editor, visual) = make_editor(cx, &path);
    let save = if platform == crate::model::keymap::Platform::Mac {
        "cmd-s"
    } else {
        "ctrl-s"
    };
    let handle = editor.read_with(visual, |view, app| view.focus_handle(app));
    visual.update(|window, app| handle.focus(window, app));
    visual.simulate_input("x");
    assert!(editor.read_with(visual, |view, _| view.is_dirty()));
    assert_eq!(
        editor.read_with(visual, |view, _| view.tab_title()),
        "● README.md"
    );
    visual.simulate_keystrokes(save);
    assert_eq!(
        editor.read_with(visual, |view, _| view.tab_title()),
        "README.md"
    );
}

#[gpui::test]
fn edit_014_view_undo_redo(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("temp directory");
    let path = dir.path().join("README.md");
    fs::write(&path, "start").expect("file");
    let platform = crate::model::keymap::Platform::current();
    cx.update(|app| app.bind_keys(key_bindings(platform)));
    let (editor, visual) = make_editor(cx, &path);
    let (undo, redo) = if platform == crate::model::keymap::Platform::Mac {
        ("cmd-z", "cmd-shift-z")
    } else {
        ("ctrl-z", "ctrl-shift-z")
    };
    let handle = editor.read_with(visual, |view, app| view.focus_handle(app));
    visual.update(|window, app| handle.focus(window, app));
    visual.simulate_keystrokes("end");
    visual.simulate_input("abc");
    assert_eq!(
        editor.read_with(visual, |view, _| view.text().to_owned()),
        "startabc"
    );
    visual.simulate_keystrokes(undo);
    assert_eq!(
        editor.read_with(visual, |view, _| view.text().to_owned()),
        "start"
    );
    visual.simulate_keystrokes(redo);
    assert_eq!(
        editor.read_with(visual, |view, _| view.text().to_owned()),
        "startabc"
    );
}
#[gpui::test]
fn edit_003_view_conflict_compare_shows_both_texts(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("temp directory");
    let path = dir.path().join("README.md");
    fs::write(&path, "buffer text").expect("file");
    let document = match Document::open(&path).expect("open") {
        OpenResult::Opened(document) => *document,
        OpenResult::Binary { .. } => panic!("text expected"),
    };
    let (editor, visual) = cx.add_window_view(|_, cx| EditorView::new(document, cx));
    editor.update(visual, |view, cx| {
        view.document.buffer_mut().insert(" local");
        view.document.check_disk(Some(b"disk text".to_vec()));
        cx.notify();
    });
    visual.draw(
        gpui::point(gpui::px(0.), gpui::px(0.)),
        gpui::size(gpui::px(800.), gpui::px(600.)),
        |_, _| gpui::div(),
    );
    let compare_bounds = visual
        .debug_bounds("Compare")
        .expect("compare button bounds");
    visual.simulate_click(compare_bounds.center(), gpui::Modifiers::default());
    visual.run_until_parked();
    let rendered = visual.debug_bounds("compare-buffer");
    assert!(rendered.is_some());
    assert!(visual.debug_bounds("compare-disk").is_some());
    assert_eq!(
        editor.read_with(visual, |view, _| view
            .compare_texts
            .as_ref()
            .map(|texts| texts.0.clone())),
        Some("buffer text local".to_owned())
    );
    assert_eq!(
        editor.read_with(visual, |view, _| view
            .compare_texts
            .as_ref()
            .map(|texts| texts.1.clone())),
        Some("disk text".to_owned())
    );
}
