//! Desktop application entry point.
mod runtime;

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use sorcar_core::{paths, store::Store};
use sorcar_rpc::profile::Profile;
use sorcar_ui::views::shell::Shell;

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
        Ok(store) => Some(std::rc::Rc::new(store)),
        Err(error) => {
            eprintln!("could not open sorcar store: {error}");
            None
        }
    };
    let _runtime = match runtime::EmbeddedRuntime::start(profile) {
        Ok(runtime) => Some(runtime),
        Err(error) => {
            eprintln!("sorcar runtime failed to start: {error}");
            None
        }
    };
    let store_for_app = store.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        cx.bind_keys(sorcar_ui::views::keys::bindings());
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
                cx.new(|cx| {
                    let mut shell = Shell::new_in(cx);
                    if let Some(store) = store {
                        shell.attach_store(store);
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
