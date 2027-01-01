mod app;
mod db;
mod editor;
mod i18n;
mod storage;
mod theme;

use app::DbHub;
use editor::{
    Backspace, Copy, Cut, Delete, Down, End, Enter, Home, Left, Paste, Right, SelectAll,
    SelectDown, SelectLeft, SelectRight, SelectUp, Tab, Up,
};
use gpui::{App, Bounds, KeyBinding, WindowBounds, WindowOptions, prelude::*, px, size};
use gpui_platform::application;
use std::sync::Arc;

fn window_icon() -> Option<Arc<image::RgbaImage>> {
    image::load_from_memory(include_bytes!("../assets/dbhub-256.png"))
        .ok()
        .map(|img| Arc::new(img.to_rgba8()))
}

fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, Some("TextInput")),
        KeyBinding::new("delete", Delete, Some("TextInput")),
        KeyBinding::new("left", Left, Some("TextInput")),
        KeyBinding::new("right", Right, Some("TextInput")),
        KeyBinding::new("shift-left", SelectLeft, Some("TextInput")),
        KeyBinding::new("shift-right", SelectRight, Some("TextInput")),
        KeyBinding::new("up", Up, Some("TextInput")),
        KeyBinding::new("down", Down, Some("TextInput")),
        KeyBinding::new("shift-up", SelectUp, Some("TextInput")),
        KeyBinding::new("shift-down", SelectDown, Some("TextInput")),
        KeyBinding::new("home", Home, Some("TextInput")),
        KeyBinding::new("end", End, Some("TextInput")),
        KeyBinding::new("ctrl-a", SelectAll, Some("TextInput")),
        KeyBinding::new("cmd-a", SelectAll, Some("TextInput")),
        KeyBinding::new("ctrl-c", Copy, Some("TextInput")),
        KeyBinding::new("cmd-c", Copy, Some("TextInput")),
        KeyBinding::new("ctrl-v", Paste, Some("TextInput")),
        KeyBinding::new("cmd-v", Paste, Some("TextInput")),
        KeyBinding::new("ctrl-x", Cut, Some("TextInput")),
        KeyBinding::new("cmd-x", Cut, Some("TextInput")),
        KeyBinding::new("enter", Enter, Some("TextInput")),
        KeyBinding::new("tab", Tab, Some("TextInput")),
        KeyBinding::new("ctrl-enter", app::RunQuery, None),
        KeyBinding::new("cmd-enter", app::RunQuery, None),
        KeyBinding::new("escape", app::CloseDialog, None),
    ]);
}

fn main() {
    application().run(|cx: &mut App| {
        bind_keys(cx);

        cx.set_app_identity("dbhub", "DBHub");

        let bounds = Bounds::centered(None, size(px(1320.), px(840.)), cx);
        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                app_id: Some("dbhub".to_string()),
                icon: window_icon(),
                ..Default::default()
            },
            |_, cx| cx.new(DbHub::new),
        );

        cx.spawn(async move |cx| {
            let window = opening.await?;
            window.update(cx, |view, window, cx| {
                window.set_window_title("DBHub");
                window.focus(&view.initial_focus(cx), cx);
                cx.activate(true);
            })?;
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
    });
}
