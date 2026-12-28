//! A few words that appear when the pointer rests on a button, for those
//! that show only a symbol.

use crate::theme::theme;
use gpui::{Context, SharedString, StatefulInteractiveElement, Window, div, prelude::*, rgb};
use std::time::Duration;

/// How long the pointer has to rest.
const DELAY: Duration = Duration::from_millis(500);

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(theme().popup))
            .border_1()
            .border_color(rgb(theme().raised))
            .shadow_lg()
            .text_xs()
            .text_color(rgb(theme().text))
            .child(self.0.clone())
    }
}

pub trait Tip: StatefulInteractiveElement + Sized {
    /// Says what the element does when the pointer rests on it.
    fn tip(self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        self.tooltip(move |_, cx| cx.new(|_| Tooltip(text.clone())).into())
            .tooltip_show_delay(DELAY)
    }
}

impl<T: StatefulInteractiveElement> Tip for T {}
