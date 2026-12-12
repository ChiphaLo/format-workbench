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
            |_, cx| cx.new(app::Workbench::new),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
