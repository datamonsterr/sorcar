//! Desktop application entry point.
mod bridge;
mod runtime;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use sorcar_core::{paths, store::Store};
use sorcar_rpc::profile::Profile;
use sorcar_terminal::daemon::endpoint_from;
use sorcar_terminal::protocol::Endpoint;
use sorcar_ui::model::bridge::SharedBridge;
use sorcar_ui::model::terminal::TerminalHost;
use sorcar_ui::views::shell::{Shell, TerminalSurfaceFactory};
use sorcar_ui::views::terminal_ptyd::ptyd_surface_factory;
use sorcar_ui::views::terminal_slot::RecordingSurface;

fn ptyd_endpoint(profile_dir: &Path) -> Endpoint {
    #[cfg(unix)]
    {
        endpoint_from(&profile_dir.join("ptyd.sock").to_string_lossy())
    }
    #[cfg(windows)]
    {
        let sanitized: String = profile_dir
            .to_string_lossy()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        endpoint_from(&format!("sorcar-ptyd-{sanitized}"))
    }
}

fn ptyd_executable() -> Option<PathBuf> {
    let parent = std::env::current_exe().ok()?.parent()?.to_path_buf();
    Some(parent.join(format!("sorcar-ptyd{}", std::env::consts::EXE_SUFFIX)))
}

fn build_terminal_factory(
    profile_dir: &Path,
    daemon_exe: Option<PathBuf>,
) -> (TerminalSurfaceFactory, Option<String>) {
    let endpoint = ptyd_endpoint(profile_dir);
    let Some(exe) = daemon_exe else {
        let notice = "Terminal daemon unavailable (could not locate sorcar-ptyd); using fallback recording surface.".to_owned();
        return (
            Arc::new(|_| Box::new(RecordingSurface::new())),
            Some(notice),
        );
    };
    match TerminalHost::connect_or_spawn(endpoint, &exe) {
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
    let (terminal_factory, terminal_notice) =
        build_terminal_factory(profile.dir(), ptyd_executable());
    let _runtime = match runtime::EmbeddedRuntime::start(profile.clone()) {
        Ok(runtime) => Some(runtime),
        Err(error) => {
            eprintln!("sorcar runtime failed to start: {error}");
            None
        }
    };

    let ui_bridge: Option<SharedBridge> = match bridge::RpcBridge::connect(&profile) {
        Ok(bridge) => Some(Arc::new(bridge)),
        Err(error) => {
            eprintln!("sorcar: UI could not connect to the runtime: {error}");
            None
        }
    };

    let store_for_app = store.clone();
    gpui_platform::application().run(move |cx: &mut App| {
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
    if let Some(runtime) = _runtime {
        runtime.shutdown();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use sorcar_ui::model::layout::{Tab, TabKind};

    #[test]
    fn ui_001_missing_ptyd_falls_back_to_recording_surface_with_notice() {
        let dir = tempfile::tempdir().expect("temp profile");
        let missing = dir.path().join("nonexistent-sorcar-ptyd");
        let (factory, notice) = build_terminal_factory(dir.path(), Some(missing));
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
