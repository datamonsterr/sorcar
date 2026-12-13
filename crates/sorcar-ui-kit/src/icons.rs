//! Typed SVG icons for controls, navigation, and providers.

use std::time::Duration;

use gpui::{Hsla, Pixels, Styled, Svg, TimedTransformation, Transformation, px, svg};

/// Standard icon dimensions in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconSize {
    /// 12 px.
    Xs,
    /// 14 px.
    Sm,
    /// 16 px.
    Md,
    /// 20 px.
    Lg,
}

impl IconSize {
    /// Returns the side length as a number of logical pixels.
    pub const fn px_value(self) -> f32 {
        match self {
            Self::Xs => 12.,
            Self::Sm => 14.,
            Self::Md => 16.,
            Self::Lg => 20.,
        }
    }

    /// Returns the side length for GPUI layouts.
    pub fn px(self) -> Pixels {
        px(self.px_value())
    }
}

macro_rules! define_icons {
    ($($(#[$doc:meta])* $variant:ident => $name:literal),+ $(,)?) => {
        /// An embedded SVG glyph with a 24 by 24 view box.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon {
            $($(#[$doc])* $variant),+
        }

        impl Icon {
            /// Every icon in the catalog.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// The filename stem used in the asset catalog.
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name),+
                }
            }

            /// The asset path to the SVG.
            pub const fn path(self) -> &'static str {
                match self {
                    $(Self::$variant => concat!("icons/", $name, ".svg")),+
                }
            }

            /// Looks up a glyph by its full asset path.
            pub fn from_path(path: &str) -> Option<Self> {
                match path {
                    $(concat!("icons/", $name, ".svg") => Some(Self::$variant),)+
                    _ => None,
                }
            }

            /// The embedded SVG document.
            pub const fn bytes(self) -> &'static [u8] {
                match self {
                    $(Self::$variant => include_bytes!(concat!("../assets/icons/", $name, ".svg"))),+
                }
            }
        }
    };
}

define_icons! {
    /// Toggle the left sidebar.
    PanelLeft => "panel-left",
    /// Toggle the right sidebar.
    PanelRight => "panel-right",
    /// Split the pane to the right.
    SplitRight => "split-right",
    /// Split the pane downward.
    SplitDown => "split-down",

    /// Add or create an item.
    Plus => "plus",
    /// Close or dismiss.
    Close => "close",
    /// Search.
    Search => "search",
    /// Reload or refresh.
    Refresh => "refresh",
    /// Confirm or indicate success.
    Check => "check",
    /// Circular alert.
    AlertCircle => "alert-circle",
    /// Triangular warning.
    AlertTriangle => "alert-triangle",
    /// Indeterminate progress.
    Spinner => "spinner",
    /// Delete an item.
    Trash => "trash",
    /// Edit an item.
    Pencil => "pencil",
    /// Copy an item.
    Copy => "copy",
    /// Open a menu of additional actions.
    MoreHorizontal => "more-horizontal",
    /// Open an external link.
    ExternalLink => "external-link",
    /// Open settings.
    Settings => "settings",

    /// Downward chevron.
    ChevronDown => "chevron-down",
    /// Rightward chevron.
    ChevronRight => "chevron-right",
    /// Upward chevron.
    ChevronUp => "chevron-up",
    /// Leftward chevron.
    ChevronLeft => "chevron-left",

    /// Terminal prompt.
    Terminal => "terminal",
    /// Chat message.
    Chat => "chat",
    /// Closed folder.
    Folder => "folder",
    /// Open folder.
    FolderOpen => "folder-open",
    /// File.
    File => "file",
    /// Light appearance.
    Sun => "sun",
    /// Dark appearance.
    Moon => "moon",
    /// Computer or local host.
    Machine => "machine",
    /// Network or remote connection.
    Network => "network",

    /// Git branch.
    GitBranch => "git-branch",
    /// Git file diff.
    GitDiff => "git-diff",
    /// Git commit.
    GitCommit => "git-commit",
    /// Stage a file in Git.
    GitStage => "git-stage",
    /// Unstage a file in Git.
    GitUnstage => "git-unstage",
    /// Discard local changes.
    GitDiscard => "git-discard",

    /// Claude provider mark.
    Claude => "claude",
    /// Codex provider mark.
    Codex => "codex",
    /// Gemini provider mark.
    Gemini => "gemini",
    /// OpenCode provider mark.
    OpenCode => "opencode",
}

impl Icon {
    /// Creates a fixed-size SVG tinted with the given colour.
    pub fn render(self, size: IconSize, color: Hsla) -> Svg {
        svg()
            .data(self.bytes())
            .size(size.px())
            .text_color(color)
            .flex_shrink_0()
    }

    /// Creates an SVG that completes one rotation every 900 milliseconds.
    pub fn render_spinning(self, size: IconSize, color: Hsla) -> Svg {
        self.render(size, color)
            .with_timed_transformation(TimedTransformation::rotation(
                Duration::from_millis(900),
                Transformation::default(),
            ))
    }
}
