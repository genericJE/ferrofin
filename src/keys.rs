//! The shortcuts that belong to the app as a whole rather than to one of
//! its pages, such as quitting, and the Mac's menu bar, which lists them.
//!
//! gpui binds nothing by itself: without this, not even cmd-q does anything.

use crate::text::tr;
use crate::ui::AppView;
use gpui::{
    App, Context, KeyBinding, Menu, MenuItem, OsAction, SystemMenuType, Window, WindowHandle,
    actions,
};

actions!(
    ferrofin,
    [
        About,
        Quit,
        Hide,
        HideOthers,
        ShowAll,
        CloseWindow,
        Minimize,
        Zoom,
        ToggleFullscreen,
        Settings,
        Search,
        Back,
        Undo,
        Redo,
        Cut,
        Copy,
        Paste,
        SelectAll,
    ]
);

/// Binds the keys, fills the menu bar and says what each action does.
/// `main` is the app's only window.
pub fn init(main: WindowHandle<AppView>, cx: &mut App) {
    cx.bind_keys(bindings());
    cx.set_menus(menus());

    cx.on_action(|_: &About, _| show_about());
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());

    in_window::<CloseWindow>(main, cx, |view, window, cx| view.close_window(window, cx));
    in_window::<Minimize>(main, cx, |_, window, _| window.minimize_window());
    in_window::<Zoom>(main, cx, |_, window, _| window.zoom_window());
    in_window::<ToggleFullscreen>(main, cx, |_, window, _| window.toggle_fullscreen());
    in_window::<Settings>(main, cx, |view, _, cx| view.show_settings(cx));
    in_window::<Search>(main, cx, |view, window, cx| view.focus_search(window, cx));
    in_window::<Back>(main, cx, |view, _, cx| view.go_back(cx));
}

/// Has `run` answer the action `A` with the window at hand. An action
/// arrives while gpui is busy with the window, which is out of reach until
/// it is done, hence the deferring.
fn in_window<A: gpui::Action>(
    main: WindowHandle<AppView>,
    cx: &mut App,
    run: fn(&mut AppView, &mut Window, &mut Context<AppView>),
) {
    cx.on_action(move |_: &A, cx| {
        cx.defer(move |cx| {
            // The window may be gone by now, which is fine.
            main.update(cx, run).ok();
        })
    });
}

/// Each system gets the keys its own apps use for these things, and no
/// others: a key that quits on one system is a surprise on the next.
fn bindings() -> Vec<KeyBinding> {
    if cfg!(target_os = "macos") {
        vec![
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-h", Hide, None),
            KeyBinding::new("alt-cmd-h", HideOthers, None),
            KeyBinding::new("cmd-w", CloseWindow, None),
            KeyBinding::new("cmd-m", Minimize, None),
            KeyBinding::new("ctrl-cmd-f", ToggleFullscreen, None),
            KeyBinding::new("cmd-,", Settings, None),
            KeyBinding::new("cmd-f", Search, None),
            KeyBinding::new("cmd-[", Back, None),
            // These reach the text field that has the focus, which is also
            // what lets the Edit menu show them.
            KeyBinding::new("cmd-z", Undo, None),
            KeyBinding::new("shift-cmd-z", Redo, None),
            KeyBinding::new("cmd-x", Cut, None),
            KeyBinding::new("cmd-c", Copy, None),
            KeyBinding::new("cmd-v", Paste, None),
            KeyBinding::new("cmd-a", SelectAll, None),
        ]
    } else if cfg!(windows) {
        vec![
            // Windows has no key for quitting other than this one, which
            // it leaves to the app to act on.
            KeyBinding::new("alt-f4", CloseWindow, None),
            KeyBinding::new("f11", ToggleFullscreen, None),
            // What its video players use.
            KeyBinding::new("alt-enter", ToggleFullscreen, None),
            KeyBinding::new("ctrl-,", Settings, None),
            KeyBinding::new("ctrl-f", Search, None),
            KeyBinding::new("ctrl-e", Search, None),
            KeyBinding::new("alt-left", Back, None),
        ]
    } else {
        // Alt with F4 is the window manager's here.
        vec![
            KeyBinding::new("ctrl-q", Quit, None),
            KeyBinding::new("ctrl-w", CloseWindow, None),
            KeyBinding::new("f11", ToggleFullscreen, None),
            KeyBinding::new("ctrl-,", Settings, None),
            KeyBinding::new("ctrl-f", Search, None),
            KeyBinding::new("alt-left", Back, None),
        ]
    }
}

/// Shows the panel every Mac app has, with the name, the icon and, when
/// started from an app bundle, the version.
#[cfg(target_os = "macos")]
fn show_about() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    if let Some(main_thread) = MainThreadMarker::new() {
        NSApplication::sharedApplication(main_thread).orderFrontStandardAboutPanel(None);
    }
}

#[cfg(not(target_os = "macos"))]
fn show_about() {}

/// The Mac's menu bar. The other systems show none.
fn menus() -> Vec<Menu> {
    vec![
        Menu::new("Ferrofin").items([
            MenuItem::action(tr("About Ferrofin"), About),
            MenuItem::separator(),
            MenuItem::action(tr("Settings…"), Settings),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(tr("Hide Ferrofin"), Hide),
            MenuItem::action(tr("Hide Others"), HideOthers),
            MenuItem::action(tr("Show All"), ShowAll),
            MenuItem::separator(),
            MenuItem::action(tr("Quit Ferrofin"), Quit),
        ]),
        Menu::new(tr("Edit")).items([
            MenuItem::os_action(tr("Undo"), Undo, OsAction::Undo),
            MenuItem::os_action(tr("Redo"), Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action(tr("Cut"), Cut, OsAction::Cut),
            MenuItem::os_action(tr("Copy"), Copy, OsAction::Copy),
            MenuItem::os_action(tr("Paste"), Paste, OsAction::Paste),
            MenuItem::os_action(tr("Select All"), SelectAll, OsAction::SelectAll),
        ]),
        // The Mac adds its own entry for full screen to a menu of this name.
        Menu::new(tr("View")).items([
            MenuItem::action(tr("Back"), Back),
            MenuItem::action(tr("Search"), Search),
        ]),
        Menu::new(tr("Window")).items([
            MenuItem::action(tr("Minimize"), Minimize),
            MenuItem::action(tr("Zoom"), Zoom),
            MenuItem::separator(),
            MenuItem::action(tr("Close Window"), CloseWindow),
        ]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    // A binding that does not parse panics, and only on the system it is
    // meant for, so all of them are tried here.
    #[test]
    fn every_binding_parses() {
        for keys in [
            "cmd-q",
            "cmd-h",
            "alt-cmd-h",
            "cmd-w",
            "cmd-m",
            "ctrl-cmd-f",
            "cmd-,",
            "cmd-f",
            "cmd-[",
            "shift-cmd-z",
            "ctrl-q",
            "ctrl-w",
            "f11",
            "alt-enter",
            "ctrl-,",
            "ctrl-f",
            "alt-left",
            "alt-f4",
        ] {
            KeyBinding::new(keys, Quit, None);
        }
        assert!(!bindings().is_empty());
    }
}
