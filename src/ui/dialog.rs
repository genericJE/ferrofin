//! What opens in front of the page and has to be closed before going on.

use super::AppView;
use super::media_info::MediaInfo;
use super::widgets::icon_button;
use crate::assets;
use crate::keys;
use crate::text::tr;
use crate::theme::theme;
use gpui::{
    AnyElement, ClipboardItem, Context, KeyDownEvent, MouseButton, MouseMoveEvent, Window,
    anchored, deferred, div, point, prelude::*, px, rgb, rgba,
};

const DIALOG_W: f32 = 640.;
/// The least room left between a dialog and the edges of the window.
const DIALOG_MARGIN: f32 = 40.;

pub(super) enum Dialog {
    MediaInfo(MediaInfo),
}

impl AppView {
    pub(super) fn open_dialog(
        &mut self,
        dialog: Dialog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_menu = None;
        self.dialog = Some(dialog);
        self.dialog_text.clear();
        // So that the escape key gets here.
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn close_dialog(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        cx.notify();
    }

    fn dialog_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let command = event.keystroke.modifiers.secondary(cx);
        match event.keystroke.key.as_str() {
            "escape" => self.close_dialog(cx),
            "c" if command => self.copy_dialog_text(cx),
            "a" if command => self.select_dialog_text(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn copy_dialog_text(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.dialog_text.selected() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn select_dialog_text(&mut self, cx: &mut Context<Self>) {
        self.dialog_text.select_all();
        cx.notify();
    }

    fn drag_dialog_text(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_text.drag(event) {
            cx.notify();
        }
    }

    /// The open dialog, over everything else. A press outside closes it.
    pub(super) fn render_dialog(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let text = &self.dialog_text;
        text.begin();
        let (title, body) = match self.dialog.as_ref()? {
            Dialog::MediaInfo(info) => {
                // In the order they are read in.
                let title = text.piece(info.title(), "\n\n");
                (title, info.render(text, cx))
            }
        };
        let room = window.viewport_size();
        let margin = px(2. * DIALOG_MARGIN);
        let panel = div()
            .w(px(DIALOG_W).min(room.width - margin))
            .max_h(room.height - margin)
            .flex()
            .flex_col()
            .rounded_lg()
            .bg(rgb(theme().popup))
            .border_1()
            .border_color(rgb(theme().raised))
            .shadow_lg()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event, _, cx| {
                    cx.stop_propagation();
                    this.dialog_text.press(event);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(Self::drag_dialog_text))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_4()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_lg()
                            .cursor_text()
                            .child(title),
                    )
                    .child(
                        icon_button("dialog-close", assets::CLOSE, tr("Close"))
                            .on_click(cx.listener(|this, _, _, cx| this.close_dialog(cx))),
                    ),
            )
            .child(
                div()
                    .id("dialog-body")
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .px_4()
                    .pb_4()
                    .child(body),
            );
        let behind = div()
            .w(room.width)
            .h(room.height)
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x000000a0))
            .occlude()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::dialog_key))
            // On a Mac these come from the Edit menu.
            .on_action(cx.listener(|this, _: &keys::Copy, _, cx| this.copy_dialog_text(cx)))
            .on_action(cx.listener(|this, _: &keys::SelectAll, _, cx| this.select_dialog_text(cx)))
            // Drawn past the edge of the panel, it goes on.
            .on_mouse_move(cx.listener(Self::drag_dialog_text))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close_dialog(cx)),
            )
            .child(panel);
        let whole = anchored().position(point(px(0.), px(0.))).child(behind);
        Some(deferred(whole).with_priority(3).into_any_element())
    }
}
