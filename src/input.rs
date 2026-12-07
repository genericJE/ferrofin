//! A deliberately small single-line text field. gpui ships no input widget;
//! this one appends and deletes at the end, pastes, and can mask its content.
//!
//! Text arrives through the platform's text input system (`EntityInputHandler`)
//! rather than raw key events, so dead keys, IME composition and tools that
//! inject text, such as a password manager's auto-type, all work.

use gpui::{
    Bounds, Context, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle,
    KeyDownEvent, Pixels, SharedString, UTF16Selection, Window, canvas, div, prelude::*, px, rgb,
};
use std::ops::Range;

pub enum FieldEvent {
    Submit,
    Tab,
}

pub struct TextField {
    pub text: String,
    placeholder: SharedString,
    masked: bool,
    /// Byte range of text still being composed (dead key or IME).
    marked: Option<Range<usize>>,
    pub focus: FocusHandle,
}

impl EventEmitter<FieldEvent> for TextField {}

impl TextField {
    pub fn new(placeholder: &str, masked: bool, cx: &mut Context<Self>) -> Self {
        Self {
            text: String::new(),
            placeholder: placeholder.to_string().into(),
            masked,
            marked: None,
            focus: cx.focus_handle(),
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let command = keystroke.modifiers.platform || keystroke.modifiers.control;
        match keystroke.key.as_str() {
            "enter" => cx.emit(FieldEvent::Submit),
            "tab" => cx.emit(FieldEvent::Tab),
            "backspace" if command || keystroke.modifiers.alt => {
                self.text.clear();
                self.marked = None;
            }
            "backspace" => {
                self.text.pop();
                self.marked = None;
            }
            "v" if command => {
                if let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.text.extend(pasted.chars().filter(|c| !c.is_control()));
                }
            }
            // Everything else is left alone, so the platform turns it into
            // text and delivers it through `replace_text_in_range`.
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl TextField {
    fn utf16_to_byte(&self, offset: usize) -> usize {
        let mut units = 0;
        for (index, ch) in self.text.char_indices() {
            if units >= offset {
                return index;
            }
            units += ch.len_utf16();
        }
        self.text.len()
    }

    fn byte_to_utf16(&self, offset: usize) -> usize {
        self.text[..offset.min(self.text.len())]
            .encode_utf16()
            .count()
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.utf16_to_byte(range.start)..self.utf16_to_byte(range.end)
    }

    /// Replaces the given range, or the text being composed, or else appends.
    fn replace(&mut self, range_utf16: Option<Range<usize>>, new_text: &str) -> usize {
        let range = range_utf16
            .map(|range| self.range_from_utf16(&range))
            .or(self.marked.clone())
            .unwrap_or(self.text.len()..self.text.len());
        let new_text: String = new_text.chars().filter(|c| !c.is_control()).collect();
        self.text.replace_range(range.clone(), &new_text);
        range.start + new_text.len()
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        if self.masked {
            return None;
        }
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.byte_to_utf16(range.start)..self.byte_to_utf16(range.end));
        Some(self.text[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        // The cursor always sits at the end.
        let end = self.text.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked
            .as_ref()
            .map(|range| self.byte_to_utf16(range.start)..self.byte_to_utf16(range.end))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(range_utf16, new_text);
        self.marked = None;
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let end = self.replace(range_utf16, new_text);
        let start = end
            - new_text
                .chars()
                .filter(|c| !c.is_control())
                .map(char::len_utf8)
                .sum::<usize>();
        self.marked = (start < end).then_some(start..end);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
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
            .relative()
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
            // Registers this field with the platform's text input system
            // for as long as it is painted and focused.
            .child({
                let entity = cx.entity();
                let focus = self.focus.clone();
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                    },
                )
                .absolute()
                .size_full()
            })
    }
}
