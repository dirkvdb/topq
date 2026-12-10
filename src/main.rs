#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

mod appearance;
mod bundled_themes;
mod config;
mod config_watch;
mod error;
mod mqtt;
mod secrets;
mod topics;
mod ui;

use gpui_kit::{AppContext, AsyncApp, Bounds, QuitMode, WindowBounds, WindowOptions, px, size};

fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    if let Err(error) = tracing_subscriber::fmt().with_env_filter(filter).try_init() {
        eprintln!("app.logging.init_failed: {error}");
    }
}

fn main() {
    init_logging();
    gpui_kit::application().with_assets(gpui_kit::assets::AllAssets).run(|cx| {
        gpui_kit::init(cx);

        appearance::init(cx);
        ui::init(cx);
        cx.set_quit_mode(QuitMode::LastWindowClosed);

        // Window bounds are platform geometry in logical pixels; content uses rem.
        let window = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1200.), px(760.)), cx))),
                window_min_size: Some(size(px(760.), px(540.))),
                ..gpui_kit::component::TitleBar::window_options()
            },
            cx,
            |window, cx| {
                window.set_window_title("TopQ");
                cx.new(|cx| ui::Explorer::new(window, cx))
            },
        );
        cx.spawn(async move |cx: &mut AsyncApp| {
            let result = window.await;
            cx.update(|cx| match result {
                Ok(_) => cx.activate(true),
                Err(error) => {
                    tracing::error!(error = %format_args!("{error:#}"), "app.window.open_failed");
                    cx.quit();
                }
            });
        })
        .detach();
    });
}
