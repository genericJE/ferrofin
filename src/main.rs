//! Ferrofin, a desktop client for Jellyfin.
//!
//! Copyright (C) 2026 John Eric
//!
//! This program is free software: you can redistribute it and/or modify it
//! under the terms of the GNU General Public License as published by the
//! Free Software Foundation, either version 3 of the License, or (at your
//! option) any later version. It comes without any warranty. See LICENSE.
//! The app icon has a license of its own, see assets/app-icon/LICENSE.md.

// Without this, Windows opens a console next to the app. Debug builds keep it
// for the messages printed there.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod assets;
mod awake;
mod config;
mod downloads;
mod filter;
#[cfg(gpu_video)]
mod gpu_video;
mod icon;
mod images;
mod input;
mod keys;
mod languages;
mod library;
mod line_edit;
mod live;
#[cfg(feature = "mpv")]
mod mpv;
#[cfg(not(feature = "mpv"))]
#[path = "mpv_stub.rs"]
mod mpv;
mod player;
mod preview;
mod profile;
mod sort;
mod store;
mod synced;
mod text;
mod text_layout;
mod theme;
mod token;
mod tooltip;
mod ui;

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};

fn main() {
    gpui_platform::application()
        .with_assets(assets::Assets)
        .run(|cx: &mut App| {
            icon::show_in_dock();
            let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
            let opening = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(720.), px(480.))),
                    icon: icon::window_icon(),
                    // Wayland finds the icon through the desktop file of this name.
                    app_id: Some("io.github.genericje.ferrofin".into()),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Ferrofin".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                |window, cx| cx.new(|cx| ui::AppView::new(window, cx)),
            );
            // gpui opens the window on a later turn of its loop, and the
            // keys and menus need the window to act on.
            cx.spawn(async move |cx| {
                let main = opening.await.expect("the app's window opens");
                cx.update(|cx| keys::init(main, cx));
            })
            .detach();
            // Closing the window ends the app, also on macOS.
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            // Bring the app to the front; otherwise the window opens behind the terminal.
            cx.activate(true);
        });
}
