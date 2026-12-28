//! A word on what was just done, which goes away by itself.

use super::AppView;
use crate::theme::theme;
use gpui::{Context, Div, SharedString, deferred, div, prelude::*, px, rgb};
use std::time::Duration;

const SHOWN_FOR: Duration = Duration::from_secs(3);

impl AppView {
    /// Says `text` at the bottom of the window for a moment, in place of
    /// what was said before.
    pub(super) fn toast(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        // Replacing the task before stops it, and with it that one's end.
        let end = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SHOWN_FOR).await;
            let _ = this.update(cx, |this, cx| {
                this.toast = None;
                cx.notify();
            });
        });
        self.toast = Some((text.into(), end));
        cx.notify();
    }

    pub(super) fn render_toast(&self) -> Option<Div> {
        let (text, _) = self.toast.as_ref()?;
        let box_ = div()
            .max_w(px(480.))
            .px_4()
            .py_2()
            .rounded_md()
            .bg(rgb(theme().raised))
            .shadow_lg()
            .truncate()
            .child(text.clone());
        let line = div().w_full().flex().justify_center().child(box_);
        // Clear of the bar for what is playing.
        let place = div().absolute().left_0().right_0().bottom(px(96.));
        Some(place.child(deferred(line).with_priority(4)))
    }
}
