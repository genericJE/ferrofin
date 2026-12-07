//! A deliberately small single-line text field. gpui ships no input widget;
//! this one appends and deletes at the end, pastes, and can mask its content.

use gpui::{
    Context, EventEmitter, FocusHandle, KeyDownEvent, SharedString, Window, div, prelude::*, px,
    rgb,
};

pub enum FieldEvent {
    Submit,
    Tab,
}

pub struct TextField {
    pub text: String,
    placeholder: SharedString,
    masked: bool,
    pub focus: FocusHandle,
}

impl EventEmitter<FieldEvent> for TextField {}

impl TextField {
    pub fn new(placeholder: &str, masked: bool, cx: &mut Context<Self>) -> Self {
        Self {
            text: String::new(),
            placeholder: placeholder.to_string().into(),
            masked,
            focus: cx.focus_handle(),
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let command = keystroke.modifiers.platform || keystroke.modifiers.control;
        match keystroke.key.as_str() {
            "enter" => cx.emit(FieldEvent::Submit),
            "tab" => cx.emit(FieldEvent::Tab),
            "backspace" if command || keystroke.modifiers.alt => self.text.clear(),
            "backspace" => {
                self.text.pop();
            }
            "v" if command => {
                if let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.text
                        .extend(pasted.chars().filter(|c| !c.is_control()));
                }
            }
            _ if command => return,
            _ => match &keystroke.key_char {
                Some(typed) => self.text.push_str(typed),
                None => return,
            },
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let shown = if self.masked {
            "•".repeat(self.text.chars().count())
        } else {
            self.text.clone()
        };
        let empty = shown.is_empty();
        div()
            .id("field")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_click(cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)))
            .h(px(34.))
            .px_3()
            .flex()
            .items_center()
            .rounded_md()
            .bg(rgb(0x0b0d11))
            .border_1()
            .border_color(rgb(if focused { 0x00a4dc } else { 0x2a2f3b }))
            .overflow_hidden()
            .cursor_text()
            .child(if empty && !focused {
                div()
                    .text_color(rgb(0x6b7180))
                    .child(self.placeholder.clone())
            } else {
                div().child(shown)
            })
            .when(focused, |field| {
                field.child(div().w(px(1.5)).h(px(16.)).ml(px(1.)).bg(rgb(0xe6e8ee)))
            })
    }
}
