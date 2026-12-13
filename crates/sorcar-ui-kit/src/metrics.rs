use gpui::{App, Global, Pixels, px};

use crate::IconSize;

/// Standard size for an individual control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ComponentSize {
    /// 22 px high for compact chrome.
    Xs,
    /// 28 px high for standard desktop controls.
    #[default]
    Sm,
    /// 34 px high for more prominent controls.
    Md,
}

impl ComponentSize {
    /// The height of a single-line control.
    pub fn height(self) -> Pixels {
        px(match self {
            Self::Xs => 22.,
            Self::Sm => 28.,
            Self::Md => 34.,
        })
    }

    /// Horizontal padding on each side of a label.
    pub fn padding_x(self) -> Pixels {
        px(match self {
            Self::Xs => 6.,
            Self::Sm => 9.,
            Self::Md => 12.,
        })
    }

    pub(crate) fn text_size(self) -> Pixels {
        px(match self {
            Self::Xs => 11.,
            Self::Sm => 12.,
            Self::Md => 13.,
        })
    }

    pub(crate) fn line_height(self) -> Pixels {
        self.text_size() + px(4.)
    }

    pub(crate) fn icon_size(self) -> IconSize {
        match self {
            Self::Xs => IconSize::Xs,
            Self::Sm => IconSize::Sm,
            Self::Md => IconSize::Md,
        }
    }
}

/// Layout density for controls and spacing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Density {
    /// Tighter margins and control heights.
    Compact,
    /// Standard desktop spacing.
    #[default]
    Default,
    /// Larger margins and hit targets.
    Comfortable,
}

impl Global for Density {}

/// Corner radii derived from Orca's 10-pixel base radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radii {
    /// Small radius for compact controls.
    pub sm: Pixels,
    /// Medium radius for cards and panels.
    pub md: Pixels,
    /// Base radius for larger surfaces.
    pub lg: Pixels,
    /// Large radius for dialogs.
    pub xl: Pixels,
    /// Fully rounded radius for pills.
    pub full: Pixels,
}

/// Gap and padding scale for layout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spacing {
    /// Gap within closely related content.
    pub xxs: Pixels,
    /// Small gap within a control.
    pub xs: Pixels,
    /// Gap between related controls.
    pub sm: Pixels,
    /// Standard padding within a group.
    pub md: Pixels,
    /// Larger group or panel padding.
    pub lg: Pixels,
    /// Gap between adjacent groups.
    pub xl: Pixels,
    /// Gap between major sections.
    pub xxl: Pixels,
}

/// Font sizes for desktop UI roles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeScale {
    /// Caption and metadata text.
    pub xs: Pixels,
    /// Compact labels and monospace UI text.
    pub sm: Pixels,
    /// Body text and standard control labels.
    pub md: Pixels,
    /// Section headings.
    pub lg: Pixels,
    /// Dialog and pane titles.
    pub xl: Pixels,
}

/// Resolved geometry and type for the UI.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThemeMetrics {
    /// Corner radii shared by all densities.
    pub radii: Radii,
    /// Density-adjusted gaps and padding.
    pub spacing: Spacing,
    /// Font sizes shared by all densities.
    pub type_scale: TypeScale,
    /// Standard control height at the selected density.
    pub control_height: Pixels,
    /// Standard list row height at the selected density.
    pub row_height: Pixels,
}

impl ThemeMetrics {
    /// Returns the metrics for a layout density.
    pub fn for_density(density: Density) -> Self {
        let (scale, control_height, row_height) = match density {
            Density::Compact => (0.8_f32, 24., 24.),
            Density::Default => (1., 28., 28.),
            Density::Comfortable => (1.25, 36., 34.),
        };
        let gap = |value: f32| px((value * scale).round());
        Self {
            radii: Radii {
                sm: px(6.),
                md: px(8.),
                lg: px(10.),
                xl: px(14.),
                full: px(9999.),
            },
            spacing: Spacing {
                xxs: gap(2.),
                xs: gap(4.),
                sm: gap(8.),
                md: gap(12.),
                lg: gap(16.),
                xl: gap(24.),
                xxl: gap(32.),
            },
            type_scale: TypeScale {
                xs: px(11.),
                sm: px(12.),
                md: px(13.),
                lg: px(15.),
                xl: px(18.),
            },
            control_height: px(control_height),
            row_height: px(row_height),
        }
    }

    /// Resolves the global density, defaulting to standard desktop spacing.
    pub fn current(cx: &App) -> Self {
        let density = cx.try_global::<Density>().copied().unwrap_or_default();
        Self::for_density(density)
    }
}
