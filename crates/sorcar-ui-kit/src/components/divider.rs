use gpui::{Div, Orientation, Role, SharedString, Stateful, prelude::*, px, rgb};

use super::identified;
use crate::theme::Palette;

/// A single-pixel separator for adjacent content.
pub struct Divider;

impl Divider {
    /// Renders a horizontal separator spanning its container.
    pub fn horizontal(id: impl Into<SharedString>, palette: &Palette) -> Stateful<Div> {
        identified(id)
            .role(Role::Splitter)
            .w_full()
            .h(px(1.))
            .flex_none()
            .bg(rgb(palette.border))
    }

    /// Renders a vertical separator spanning the height of its flex row.
    pub fn vertical(id: impl Into<SharedString>, palette: &Palette) -> Stateful<Div> {
        identified(id)
            .role(Role::Splitter)
            .aria_orientation(Orientation::Vertical)
            .w(px(1.))
            .self_stretch()
            .flex_none()
            .bg(rgb(palette.border))
    }
}
