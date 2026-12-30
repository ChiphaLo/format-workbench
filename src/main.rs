#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod app;
mod core;
mod encoder;
mod settings;
mod settings_view;
mod text_input;
mod validation;
mod workflow;
use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
fn main() {
    if std::env::args().any(|a| a == "--self-test") {
        if let Err(e) = app::self_test() {
            eprintln!("{e:#}");
            std::process::exit(1);
        }
        return;
    }
    gpui_platform::application().run(|cx: &mut App| {
        text_input::bind_keys(cx);
        cx.on_app_quit(|_| {
            workflow::shutdown(std::time::Duration::from_secs(5));
            async {}
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1220.), px(800.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Format Workbench · 格式工作台".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(1020.), px(720.))),
                ..Default::default()
            },
            |window, cx| {
                let view = cx.new(app::Workbench::new);
                let handle = view.downgrade();
                window.on_window_should_close(cx, move |_, cx| {
                    handle.update(cx, |w, cx| w.may_close(cx)).unwrap_or(true)
                });
                view
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
