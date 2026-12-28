//! What opens in front of the page and has to be closed before going on.

use super::AppView;
use super::media_info::MediaInfo;
use super::widgets::icon_button;
use crate::assets;
use crate::text::tr;
use crate::theme::theme;
use gpui::{
    AnyElement, Context, KeyDownEvent, MouseButton, SharedString, Window, anchored, deferred, div,
    point, prelude::*, px, rgb, rgba,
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
        // So that the escape key gets here.
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn close_dialog(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        cx.notify();
    }

    fn dialog_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            cx.stop_propagation();
            self.close_dialog(cx);
        }
    }

    /// The open dialog, over everything else. A press outside closes it.
    pub(super) fn render_dialog(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (title, body): (SharedString, _) = match self.dialog.as_ref()? {
            Dialog::MediaInfo(info) => (info.title().into(), info.render(cx)),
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
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close_dialog(cx)),
            )
            .child(panel);
        let whole = anchored().position(point(px(0.), px(0.))).child(behind);
        Some(deferred(whole).with_priority(3).into_any_element())
    }
}
