//! Embedded UI fonts and icons for GPUI applications.

use std::borrow::Cow;

use gpui::{App, AssetSource, Result, SharedString};

use crate::icons::Icon;

/// Font family name of the bundled Geist faces.
pub const UI_FONT_FAMILY: &str = "Geist";

const FONTS: &[(&str, &[u8])] = &[
    (
        "fonts/Geist-Regular.ttf",
        include_bytes!("../assets/fonts/Geist-Regular.ttf"),
    ),
    (
        "fonts/Geist-Bold.ttf",
        include_bytes!("../assets/fonts/Geist-Bold.ttf"),
    ),
];

/// Asset source for the bundled UI fonts and typed icons.
pub struct UiKitAssets;

impl AssetSource for UiKitAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let bytes = FONTS
            .iter()
            .find_map(|&(font_path, bytes)| (font_path == path).then_some(bytes))
            .or_else(|| Icon::from_path(path).map(Icon::bytes));
        Ok(bytes.map(Cow::Borrowed))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let prefix = path.trim_end_matches('/');
        let in_directory = |asset: &&str| {
            prefix.is_empty() || asset.rsplit_once('/').is_some_and(|(dir, _)| dir == prefix)
        };
        Ok(FONTS
            .iter()
            .map(|&(path, _)| path)
            .chain(Icon::ALL.iter().copied().map(Icon::path))
            .filter(in_directory)
            .map(SharedString::from)
            .collect())
    }
}

/// Registers the bundled Geist Regular and Bold faces with the app text system.
pub fn register_fonts(cx: &App) -> Result<()> {
    cx.text_system().add_fonts(
        FONTS
            .iter()
            .map(|&(_, bytes)| Cow::Borrowed(bytes))
            .collect(),
    )
}
