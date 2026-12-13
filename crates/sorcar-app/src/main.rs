//! Desktop application entry point.
mod bridge;
mod runtime;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use sorcar_core::{paths, store::Store};
use sorcar_rpc::profile::Profile;
use sorcar_ui::model::bridge::SharedBridge;
use sorcar_ui::model::terminal::TerminalHost;
use sorcar_ui::views::shell::{Shell, TerminalSurfaceFactory};
use sorcar_ui::views::terminal_ptyd::ptyd_surface_factory;
use sorcar_ui::views::terminal_slot::RecordingSurface;
use sorcar_ui_kit::{UiKitAssets, register_fonts};

fn ptyd_executable() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("SORCAR_PTYD_EXE").filter(|path| !path.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let parent = std::env::current_exe().ok()?.parent()?.to_path_buf();
    Some(parent.join(format!("sorcar-ptyd{}", std::env::consts::EXE_SUFFIX)))
}

fn build_terminal_factory(
    profile_dir: &Path,
    daemon_exe: Option<PathBuf>,
    runtime: Option<&runtime::EmbeddedRuntime>,
    bridge: Option<SharedBridge>,
) -> (TerminalSurfaceFactory, Option<String>) {
    let (Some(exe), Some(runtime), Some(bridge)) = (daemon_exe, runtime, bridge) else {
        let notice = "Terminal unavailable (sorcar-ptyd or runtime missing); using fallback recording surface.".to_owned();
        return (
            Arc::new(|_| Box::new(RecordingSurface::new())),
            Some(notice),
        );
    };
    let endpoint = sorcar_runtime::ptyd_endpoint(profile_dir);
    let handle = runtime.tokio();
    match handle.block_on(TerminalHost::connect_or_spawn(
        endpoint,
        &exe,
        handle.clone(),
        bridge,
    )) {
        Ok(host) => (ptyd_surface_factory(host), None),
        Err(error) => {
            let notice = format!(
                "Terminal daemon failed to start ({error}); using fallback recording surface."
            );
            eprintln!("sorcar-ptyd fallback: {notice}");
            (
                Arc::new(|_| Box::new(RecordingSurface::new())),
                Some(notice),
            )
        }
    }
}

fn main() {
    let profile = match Profile::resolve() {
        Ok(profile) => profile,
        Err(error) => {
            eprintln!("could not resolve sorcar profile: {error}");
            return;
        }
    };
    if let Err(error) = std::fs::create_dir_all(profile.dir()) {
        eprintln!("could not create sorcar profile: {error}");
    }
    let store = match Store::open(paths::db_path(profile.dir())) {
        Ok(store) => Some(Rc::new(store)),
        Err(error) => {
            eprintln!("could not open sorcar store: {error}");
            None
        }
    };
    let runtime = match runtime::EmbeddedRuntime::start(profile.clone()) {
        Ok(runtime) => Some(runtime),
        Err(error) => {
            eprintln!("sorcar runtime failed to start: {error}");
            None
        }
    };

    let ui_bridge: Option<SharedBridge> = runtime.as_ref().map(|runtime| {
        Arc::new(bridge::LocalBridge::new(
            runtime.tokio().clone(),
            runtime.client(),
        )) as SharedBridge
    });
    let (terminal_factory, terminal_notice) = build_terminal_factory(
        profile.dir(),
        ptyd_executable(),
        runtime.as_ref(),
        ui_bridge.clone(),
    );

    let store_for_app = store.clone();
    let app = gpui_platform::application().with_assets(UiKitAssets);
    app.run(move |cx: &mut App| {
        if let Err(error) = register_fonts(cx) {
            eprintln!("could not register Geist fonts: {error}");
        }
        cx.bind_keys(sorcar_ui::views::keys::all_bindings());
        let bounds = Bounds::centered(None, size(px(1200.0), px(800.0)), cx);
        cx.on_window_closed(|cx, _window_id| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(Shell::title()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |_, cx| {
                let store = store_for_app.clone();
                let factory = Arc::clone(&terminal_factory);
                let notice = terminal_notice.clone();
                let ui_bridge = ui_bridge.clone();
                cx.new(|cx| {
                    let mut shell = Shell::new_in(cx);
                    shell.set_terminal_surface_factory(factory);
                    if let Some(bridge) = ui_bridge {
                        shell.set_bridge(bridge, cx);
                    }
                    if let Some(message) = notice {
                        shell.set_notice(message);
                    }
                    if let Some(store) = store {
                        shell.attach_store_in(store, cx);
                    }
                    shell
                })
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
    if let Some(runtime) = runtime {
        runtime.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sorcar_ui::model::layout::{Tab, TabKind};

    #[test]
    fn ui_001_missing_ptyd_falls_back_to_recording_surface_with_notice() {
        let dir = tempfile::tempdir().expect("temp profile");
        let missing = dir.path().join("nonexistent-sorcar-ptyd");
        let runtime =
            runtime::EmbeddedRuntime::start(Profile::at(dir.path())).expect("runtime starts");
        let bridge = Arc::new(bridge::LocalBridge::new(
            runtime.tokio().clone(),
            runtime.client(),
        ));
        let (factory, notice) =
            build_terminal_factory(dir.path(), Some(missing), Some(&runtime), Some(bridge));
        assert!(
            notice
                .as_deref()
                .is_some_and(|msg| msg.contains("fallback recording surface")),
            "expected fallback notice, got {notice:?}"
        );
        let tab = Tab {
            id: "t-1".into(),
            title: "Terminal 1".into(),
            kind: TabKind::Terminal { cwd: ".".into() },
        };
        let surface = factory(&tab);
        assert!(surface.is_alive());
    }
}
