use gpui::{Div, FontWeight, Role, SharedString, Stateful, div, prelude::*, px, rgb};

use super::identified;
use crate::theme::Palette;

/// A section label with space for trailing actions.
pub struct SectionHeader;

impl SectionHeader {
    /// Renders an uppercase label. Append actions as children after the title.
    pub fn render(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        palette: &Palette,
    ) -> Stateful<Div> {
        let title = title.into();
        let label = tracked(&title.to_uppercase());
        identified(id)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .min_h(px(22.))
            .font_family(palette.font_ui())
            .child(
                div()
                    .id("heading")
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(title)
                    .text_size(px(11.))
                    .line_height(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.muted_text))
                    .truncate()
                    .child(label),
            )
    }
}

fn tracked(title: &str) -> String {
    // GPUI has no letter spacing style. Use hair spaces between Latin letters
    // and digits while preserving the shaping of other scripts.
    let mut label = String::new();
    let mut previous = false;
    for character in title.chars() {
        let is_alphanumeric = character.is_ascii_alphanumeric();
        if previous && is_alphanumeric {
            label.push('\u{200a}');
        }
        label.push(character);
        previous = is_alphanumeric;
    }
    label
}
