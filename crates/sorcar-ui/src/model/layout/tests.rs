#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use crate::model::layout::{
    Layout, LayoutNode, LayoutTabsExt, LayoutTreeExt, SplitAxis, SplitDirection, Tab, TabKind,
    WorkspaceLayouts,
};
use sorcar_core::store::Store;
fn t(id: &str) -> Tab {
    Tab {
        id: id.into(),
        title: id.into(),
        kind: TabKind::Terminal { cwd: "/tmp".into() },
    }
}
#[test]
fn ui_002_split_right_then_down_builds_nested_tree() {
    let mut l = Layout::new("A");
    l.split("A", SplitDirection::Right, "B").unwrap();
    l.split("B", SplitDirection::Down, "C").unwrap();
    assert_eq!(
        l.root,
        LayoutNode::Split {
            axis: SplitAxis::Horizontal,
            children: vec![
                LayoutNode::Leaf("A".into()),
                LayoutNode::Split {
                    axis: SplitAxis::Vertical,
                    children: vec![LayoutNode::Leaf("B".into()), LayoutNode::Leaf("C".into())],
                    ratios: vec![0.5, 0.5],
                }
            ],
            ratios: vec![0.5, 0.5],
        }
    );
}
#[test]
fn ui_002_close_pane_focuses_reading_neighbor() {
    let mut l = Layout::new("A");
    l.split("A", SplitDirection::Right, "N");
    l.split("N", SplitDirection::Right, "B");
    l.focused_pane = "B".into();
    assert!(l.close_pane("B"));
    assert_eq!(l.focused_pane, "N");
}
#[test]
fn ui_002_close_pane_nested_axis_focuses_touching_neighbor() {
    let mut l = Layout::new("A");
    l.split("A", SplitDirection::Right, "B");
    l.split("A", SplitDirection::Down, "C");
    l.split("A", SplitDirection::Right, "N");
    l.focused_pane = "B".into();
    assert!(l.close_pane("B"));
    assert_eq!(l.focused_pane, "N");
}
#[test]
fn ui_002_close_pane_keeps_existing_focus_when_another_pane_is_active() {
    let mut l = Layout::new("A");
    l.split("A", SplitDirection::Right, "N");
    l.split("N", SplitDirection::Right, "B");
    l.focused_pane = "A".into();
    assert!(l.close_pane("B"));
    assert_eq!(l.focused_pane, "A");
}
#[test]
fn ui_002_close_middle_group_focuses_sibling_leaf_at_closed_edge() {
    let mut l = Layout::new("A");
    l.split("A", SplitDirection::Right, "B");
    l.split("A", SplitDirection::Right, "N");
    l.focused_pane = "N".into();
    assert!(l.close_pane("N"));
    assert_eq!(l.focused_pane, "A");
}
#[test]
fn ui_004_move_tabs_reorders_atomically() {
    let mut l = Layout::new("p");
    for x in ["a", "b", "c"] {
        l.open_tab("p", t(x));
    }
    l.move_tabs(&[
        ("c".into(), "p".into(), 0),
        ("a".into(), "p".into(), 1),
        ("b".into(), "p".into(), 2),
    ])
    .unwrap();
    assert_eq!(
        l.panes["p"]
            .tabs
            .iter()
            .map(|t| t.id.as_str())
            .collect::<Vec<_>>(),
        vec!["c", "a", "b"]
    );
}
#[test]
fn ui_004_refused_move_batch_leaves_tabs_unchanged() {
    let mut l = Layout::new("p");
    l.open_tab("p", t("a"));
    let before = l.panes.clone();
    assert!(
        l.move_tabs(&[
            ("a".into(), "p".into(), 0),
            ("missing".into(), "p".into(), 0)
        ])
        .is_err()
    );
    assert_eq!(l.panes, before);
}
#[test]
fn ui_004_move_batch_matches_stepwise_move_sequence() {
    let mut batch = Layout::new("p");
    for id in ["a", "b", "c", "d"] {
        batch.open_tab("p", t(id));
    }
    let mut stepwise = batch.clone();
    let moves = [("d", 0), ("c", 1), ("b", 2), ("a", 3)];
    batch
        .move_tabs(&moves.map(|(id, index)| (id.to_owned(), "p".into(), index)))
        .unwrap();
    for (id, index) in moves {
        stepwise
            .move_tabs(&[(id.into(), "p".into(), index)])
            .unwrap();
    }
    assert_eq!(batch, stepwise);
    assert_eq!(
        batch.panes["p"]
            .tabs
            .iter()
            .map(|tab| tab.id.as_str())
            .collect::<Vec<_>>(),
        vec!["d", "c", "b", "a"]
    );
}
#[test]
fn ui_004_move_batch_refuses_unknown_destination_atomically() {
    let mut l = Layout::new("p");
    l.open_tab("p", t("a"));
    let before = l.clone();
    assert!(
        l.move_tabs(&[("a".into(), "missing-pane".into(), 0)])
            .is_err()
    );
    assert_eq!(l, before);
}
#[test]
fn ui_004_reopens_closed_terminal_with_same_cwd_and_title() {
    let mut l = Layout::new("p");
    let mut tab = t("term");
    tab.title = "Shell".into();
    l.open_tab("p", tab.clone());
    l.close_tabs(&["term".into()], true, |_| false);
    assert_eq!(l.reopen_closed_tab(), Some("term".into()));
    assert_eq!(l.panes["p"].tabs[0], tab);
}
#[test]
fn ui_002_move_tab_to_edge_creates_split() {
    let mut l = Layout::new("p");
    l.open_tab("p", t("a"));
    l.open_tab("p", t("b"));
    assert_eq!(
        l.move_tab_to_edge("b", "p", SplitDirection::Right, "q"),
        Some("q".into())
    );
    assert_eq!(l.pane_order(), vec!["p", "q"]);
    assert_eq!(
        l.panes["p"]
            .tabs
            .iter()
            .map(|tab| tab.id.as_str())
            .collect::<Vec<_>>(),
        vec!["a"]
    );
    assert_eq!(
        l.panes["q"]
            .tabs
            .iter()
            .map(|tab| tab.id.as_str())
            .collect::<Vec<_>>(),
        vec!["b"]
    );
    assert_eq!(
        l.find_tab("b").map(|(pane, tab)| (pane, tab.id.as_str())),
        Some(("q".into(), "b"))
    );
    assert_eq!(l.active_tab().map(|tab| tab.id.as_str()), Some("b"));
}
#[test]
fn ui_005_layout_survives_two_json_round_trips() {
    let mut l = Layout::new("A");
    l.split("A", SplitDirection::Right, "B");
    l.open_tab("B", t("term"));
    let once: Layout = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
    let twice: Layout = serde_json::from_str(&serde_json::to_string(&once).unwrap()).unwrap();
    assert_eq!(l, twice);
}
#[test]
fn ui_005_round_trip_does_not_mutate_source_layout() {
    let mut l = Layout::new("left");
    l.split("left", SplitDirection::Down, "lower");
    l.open_tab("lower", t("terminal"));
    let before = l.clone();
    let json = serde_json::to_string(&l).unwrap();
    let restored: Layout = serde_json::from_str(&json).unwrap();
    assert_eq!(restored, before);
    assert_eq!(l, before);
}
#[test]
fn ui_005_round_trip_keeps_tab_order_and_active_tab() {
    let mut l = Layout::new("p");
    l.open_tab("p", t("one"));
    l.open_tab("p", t("two"));
    let restored: Layout = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
    assert_eq!(
        restored.panes["p"]
            .tabs
            .iter()
            .map(|tab| tab.id.as_str())
            .collect::<Vec<_>>(),
        vec!["one", "two"]
    );
    assert_eq!(restored.panes["p"].active_tab.as_deref(), Some("two"));
}
#[test]
fn ui_005_workspace_switch_restores_layout_and_focus_from_store() {
    let store = Store::open_in_memory().unwrap();
    let mut layouts = WorkspaceLayouts::default();
    let mut a = Layout::new("A");
    a.split("A", SplitDirection::Right, "B");
    a.focused_pane = "B".into();
    layouts.save_active("a", a.clone());
    layouts.save_active("b", Layout::new("X"));
    layouts.switch_to("a");
    layouts.persist(&store, "layouts").unwrap();
    let mut restored = WorkspaceLayouts::restore(&store, "layouts")
        .unwrap()
        .unwrap();
    assert_eq!(restored.switch_to("a").unwrap(), &a);
    assert_eq!(restored.switch_to("b").unwrap().pane_order(), vec!["X"]);
    assert_eq!(
        restored.switch_to("a").unwrap().pane_order(),
        vec!["A", "B"]
    );
    assert_eq!(restored.switch_to("a").unwrap().focused_pane, "B");
}
