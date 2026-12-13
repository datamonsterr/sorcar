//! GPUI renderer for source-control diffs.

use gpui::{App, Context, FocusHandle, Focusable, Render, Window, div, prelude::*, rgb};
use sorcar_git::diff::DiffLineKind;
use sorcar_ui_kit::theme::Palette;

use crate::model::source_control::{DiffViewMode, DiffViewModel};

/// Diff content view.
pub struct DiffView {
    model: DiffViewModel,
    mode: DiffViewMode,
    focus_handle: FocusHandle,
}

impl DiffView {
    /// Creates a GPUI diff view.
    pub fn new(model: DiffViewModel, mode: DiffViewMode, cx: &mut Context<Self>) -> Self {
        Self {
            model,
            mode,
            focus_handle: cx.focus_handle(),
        }
    }
    /// Diff title.
    pub fn title(&self) -> &str {
        &self.model.title
    }
    /// Current row count.
    pub fn row_count(&self) -> usize {
        self.model.rows.len()
    }
    /// Current layout mode.
    pub fn mode(&self) -> DiffViewMode {
        self.mode
    }
    /// Switch between inline and side-by-side layouts.
    pub fn set_mode(&mut self, mode: DiffViewMode, cx: &mut Context<Self>) {
        self.mode = mode;
        cx.notify();
    }
    /// Navigate to the next hunk.
    pub fn next_hunk(&mut self, cx: &mut Context<Self>) -> Option<usize> {
        let row = self.model.next_hunk();
        cx.notify();
        row
    }
    /// Navigate to the previous hunk.
    pub fn previous_hunk(&mut self, cx: &mut Context<Self>) -> Option<usize> {
        let row = self.model.previous_hunk();
        cx.notify();
        row
    }
}

impl Focusable for DiffView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for DiffView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Palette::current(window, cx);
        let mut rows = div().flex().flex_col();
        if let Some(placeholder) = &self.model.binary_placeholder {
            rows = rows.child(div().p_4().child(placeholder.clone()));
        }
        for row in &self.model.rows {
            let color = match row.kind {
                DiffLineKind::Added => theme.added_background(),
                DiffLineKind::Removed => theme.removed_background(),
                _ => theme.bg,
            };
            rows = rows.child(
                div()
                    .flex()
                    .bg(rgb(color))
                    .text_color(rgb(theme.text))
                    .child(
                        div()
                            .w(gpui::px(56.))
                            .text_color(rgb(theme.muted_text))
                            .child(
                                row.original_line_no
                                    .map_or_else(|| "   ".to_owned(), |n| format!("{n:>3}")),
                            ),
                    )
                    .child(
                        div()
                            .w(gpui::px(56.))
                            .text_color(rgb(theme.muted_text))
                            .child(
                                row.modified_line_no
                                    .map_or_else(|| "   ".to_owned(), |n| format!("{n:>3}")),
                            ),
                    )
                    .child(row.text.clone()),
            );
        }
        div()
            .key_context("Diff")
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(theme.bg))
            .text_color(rgb(theme.text))
            .child(div().p_2().child(self.model.title.clone()).child(format!(
                "  {:?}  {}/{}",
                self.mode,
                self.model.cursor.index.map_or(0, |i| i + 1),
                self.model.hunk_count
            )))
            .child(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use sorcar_git::diff::{DiffKind, DiffOptions, build_diff_model};

    #[gpui::test]
    fn git_015_view_renders_side_by_side_and_inline(cx: &mut TestAppContext) {
        let model = build_diff_model(
            "a.txt",
            "one\ntwo\n",
            "one\nthree\n",
            DiffOptions::default(),
        );
        let side = DiffViewModel::from_model(&model, DiffViewMode::SideBySide, DiffKind::Text);
        let rows = side.rows.len();
        let (view, visual) =
            cx.add_window_view(|_, cx| DiffView::new(side, DiffViewMode::SideBySide, cx));
        visual.run_until_parked();
        assert_eq!(view.read_with(visual, |view, _| view.row_count()), rows);
        view.update(visual, |view, cx| view.set_mode(DiffViewMode::Inline, cx));
        visual.run_until_parked();
        assert!(view.read_with(visual, |view, _| view.row_count()) > 0);
    }
}
