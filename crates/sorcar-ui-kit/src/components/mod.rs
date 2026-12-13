use gpui::{Div, SharedString, Stateful, div, prelude::*};

mod badge;
mod button;
mod card;
mod collapsible;
mod dialog;
mod divider;
mod dropdown_menu;
mod empty_state;
mod icon_button;
mod list_row;
mod popover;
mod section_header;
mod select;
mod status_dot;
mod tabs;
mod text_input;
mod toast;
mod tooltip;

pub use badge::{Badge, BadgeTone};
pub use button::{Button, ButtonStyle};
pub use card::Card;
pub use collapsible::Collapsible;
pub use dialog::Dialog;
pub use divider::Divider;
pub use dropdown_menu::DropdownMenu;
pub use empty_state::EmptyState;
pub use icon_button::{IconButton, IconButtonStyle};
pub use list_row::ListRow;
pub use popover::Popover;
pub use section_header::SectionHeader;
pub use select::Select;
pub use status_dot::{StatusDot, StatusTone};
pub use tabs::{TabItem, TabStrip, Tabs, TabsStyle};
pub use text_input::{TextInput, TextInputEvent};
pub use toast::{ToastTone, ToastView};
pub use tooltip::Tooltip;

pub(super) fn identified(id: impl Into<SharedString>) -> Stateful<Div> {
    let id = id.into();
    div().id(id.clone()).debug_selector(move || id.to_string())
}
