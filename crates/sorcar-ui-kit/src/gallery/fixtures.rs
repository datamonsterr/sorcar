use gpui::{AnyElement, App, FontWeight, div, prelude::*, px, rgb};

use crate::theme::Palette;
use crate::{
    Badge, BadgeTone, Button, ButtonStyle, Card, Collapsible, ComponentSize, Dialog, Divider,
    DropdownMenu, EmptyState, Icon, IconButton, IconButtonStyle, ListRow, Popover, SectionHeader,
    Select, StatusDot, StatusTone, TabItem, TabStrip, Tabs, TabsStyle, TextInput, ToastTone,
    ToastView, Tooltip,
};

/// A component example with a stable root debug selector.
pub struct Fixture {
    /// Public type the fixture renders.
    pub component: &'static str,
    /// Selector of the component's root element.
    pub selector: &'static str,
    render: fn(&'static str, &Palette, &mut App) -> AnyElement,
}

impl Fixture {
    /// Renders the component with the requested palette.
    pub fn render(&self, palette: &Palette, cx: &mut App) -> AnyElement {
        (self.render)(self.selector, palette, cx)
    }
}

macro_rules! fixture {
    ($name:ident, $component:ident, $selector:literal, |$id:ident, $palette:ident, $cx:ident| $render:expr) => {
        pub(super) const $name: Fixture = Fixture {
            component: stringify!($component),
            selector: $selector,
            render: |$id, $palette, $cx| ($render).into_any_element(),
        };
    };
}

fixture!(BUTTON, Button, "fixture-button", |id, p, _cx| {
    Button::with_icon(
        id,
        Icon::Plus,
        "Create workspace",
        ButtonStyle::Primary,
        ComponentSize::Sm,
        p,
    )
});
fixture!(
    ICON_BUTTON,
    IconButton,
    "fixture-icon-button",
    |id, p, _cx| {
        IconButton::with_shortcut(
            id,
            Icon::Search,
            "Find files",
            "Ctrl+P",
            IconButtonStyle::Ghost,
            ComponentSize::Sm,
            p,
        )
    }
);
fixture!(TOOLTIP, Tooltip, "fixture-tooltip", |id, p, _cx| {
    Tooltip::render(id, "Find files", Some("Ctrl+P".into()), p)
});
fixture!(DIVIDER, Divider, "fixture-divider", |id, p, _cx| {
    Divider::horizontal(id, p)
});
fixture!(
    SECTION_HEADER,
    SectionHeader,
    "fixture-section-header",
    |id, p, _cx| {
        SectionHeader::render(id, "Workspaces", p).child(IconButton::sized(
            "fixture-section-action",
            Icon::Plus,
            "Add workspace",
            IconButtonStyle::Ghost,
            ComponentSize::Xs,
            p,
        ))
    }
);
fixture!(
    EMPTY_STATE,
    EmptyState,
    "fixture-empty-state",
    |id, p, _cx| {
        EmptyState::render(
            id,
            Icon::Folder,
            "No workspaces",
            "Create a workspace to get started.",
            p,
        )
    }
);
fixture!(STATUS_DOT, StatusDot, "fixture-status-dot", |id, p, _cx| {
    StatusDot::render(id, StatusTone::Idle, p)
});
fixture!(LIST_ROW, ListRow, "fixture-list-row", |id, p, _cx| {
    ListRow::render(id, true, p).child("Selected workspace")
});
fixture!(TABS, Tabs, "fixture-tabs", |id, p, _cx| {
    Tabs::render(id, TabsStyle::Segmented, p).child(TabItem::render(
        "fixture-tabs-item",
        "Overview",
        true,
        p,
    ))
});
fixture!(TAB_ITEM, TabItem, "fixture-tab-item", |id, p, _cx| {
    TabItem::with_meta(id, "README.md", Some(Icon::File), true, true, p)
        .child(TabItem::close_button("fixture-tab-close", p))
});
fixture!(TAB_STRIP, TabStrip, "fixture-tab-strip", |id, p, _cx| {
    TabStrip::render(id, p)
        .child(TabItem::with_meta(
            "fixture-strip-terminal",
            "Terminal",
            Some(Icon::Terminal),
            true,
            false,
            p,
        ))
        .child(TabItem::render("fixture-strip-file", "README.md", false, p))
});
fixture!(DIALOG, Dialog, "fixture-dialog", |id, p, _cx| {
    Dialog::render(id, p)
        .p_4()
        .gap_3()
        .child(Card::header(
            "Create workspace",
            "Choose a name for the new branch.",
            p,
        ))
        .child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .child(Button::render(
                    "dialog-cancel",
                    "Cancel",
                    ButtonStyle::Outline,
                    p,
                ))
                .child(Button::render(
                    "dialog-create",
                    "Create",
                    ButtonStyle::Primary,
                    p,
                )),
        )
});
fixture!(TEXT_INPUT, TextInput, "fixture-text-input", |id, p, cx| {
    input(
        id,
        Icon::Search,
        ComponentSize::Sm,
        "Find in workspace",
        p,
        cx,
    )
});
fixture!(BADGE, Badge, "fixture-badge", |id, p, _cx| Badge::tone(
    id,
    "Neutral",
    BadgeTone::Neutral,
    p
));
fixture!(TOAST, ToastView, "fixture-toast", |id, p, _cx| {
    ToastView::tone(id, "A new version is available.", ToastTone::Info, p)
});
fixture!(CARD, Card, "fixture-card", |id, p, _cx| {
    Card::render(id, p).child(Card::header(
        "Local machine",
        "Run workspaces on this device.",
        p,
    ))
});
fixture!(
    COLLAPSIBLE,
    Collapsible,
    "fixture-collapsible",
    |id, p, _cx| {
        Collapsible::render(id, "Read workspace files", true, p)
            .child(Collapsible::body(p).child("README.md"))
    }
);
fixture!(POPOVER, Popover, "fixture-popover", |id, p, _cx| {
    Popover::render(id, p)
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .child("Workspace details"),
        )
        .child(
            div()
                .text_color(rgb(p.muted_text))
                .text_size(px(12.))
                .child("main · Local machine"),
        )
});
fixture!(
    DROPDOWN_MENU,
    DropdownMenu,
    "fixture-dropdown-menu",
    |id, p, _cx| {
        DropdownMenu::render(id, p).child(DropdownMenu::item(
            "fixture-menu-rename",
            "Rename",
            Some(Icon::Pencil),
            Some("F2".into()),
            false,
            false,
            p,
        ))
    }
);
fixture!(SELECT, Select, "fixture-select", |id, p, _cx| {
    Select::render(id, "Terminal", false, p)
});

/// One fixture for each public UI component.
pub static FIXTURES: &[Fixture] = &[
    BUTTON,
    LIST_ROW,
    TAB_STRIP,
    DIALOG,
    TEXT_INPUT,
    BADGE,
    TOAST,
    ICON_BUTTON,
    TOOLTIP,
    DIVIDER,
    SECTION_HEADER,
    EMPTY_STATE,
    STATUS_DOT,
    CARD,
    COLLAPSIBLE,
    POPOVER,
    DROPDOWN_MENU,
    SELECT,
    TABS,
    TAB_ITEM,
];

pub(super) fn input(
    id: &'static str,
    icon: Icon,
    size: ComponentSize,
    placeholder: &'static str,
    palette: &Palette,
    cx: &mut App,
) -> gpui::Entity<TextInput> {
    cx.new(|cx| {
        let mut input = TextInput::new(id, cx).with_icon(icon).with_size(size);
        input.set_palette(palette.clone(), cx);
        input.reset("", placeholder, cx);
        input
    })
}
