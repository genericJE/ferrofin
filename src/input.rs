//! A deliberately small single-line text field. gpui ships no input widget;
//! this one appends and deletes at the end, pastes, and can mask its content.
//!
//! Text arrives through the platform's text input system (`EntityInputHandler`)
//! rather than raw key events, so dead keys, IME composition and tools that
//! inject text, such as a password manager's auto-type, all work.

use crate::assets;
use crate::tooltip::Tip;
use gpui::{
    Bounds, Context, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle,
    KeyDownEvent, Pixels, SharedString, UTF16Selection, Window, canvas, div, prelude::*, px, rgb,
    svg,
};
use std::ops::Range;

pub enum FieldEvent {
    Submit,
    Tab,
    /// The text is different now, by typing or otherwise.
    Changed,
}

pub struct TextField {
    text: String,
    placeholder: SharedString,
    masked: bool,
    /// Shows a button that empties the field. Escape does the same, and
    /// leaves the field if it is empty already.
    clearable: bool,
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
            clearable: false,
            marked: None,
            focus: cx.focus_handle(),
        }
    }

    pub fn clearable(mut self) -> Self {
        self.clearable = true;
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Puts text into the field without reporting a change.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.text = text.to_string();
        self.marked = None;
        cx.notify();
    }

    /// Empties the field without reporting a change, for when its text no
    /// longer means anything.
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.set_text("", cx);
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.reset(cx);
        cx.emit(FieldEvent::Changed);
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let command = keystroke.modifiers.platform || keystroke.modifiers.control;
        match keystroke.key.as_str() {
            "enter" => cx.emit(FieldEvent::Submit),
            "tab" => cx.emit(FieldEvent::Tab),
            "escape" if self.clearable && self.text.is_empty() => window.blur(cx),
            "escape" if self.clearable => self.clear(cx),
            "backspace" if self.text.is_empty() => {}
            "backspace" if command || keystroke.modifiers.alt => self.clear(cx),
            "backspace" => {
                self.text.pop();
                self.marked = None;
                cx.emit(FieldEvent::Changed);
            }
            "v" if command => {
                if let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.text.extend(pasted.chars().filter(|c| !c.is_control()));
                    cx.emit(FieldEvent::Changed);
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
        cx.emit(FieldEvent::Changed);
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
        cx.emit(FieldEvent::Changed);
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
            // gpui keeps the focus where it is when something that takes
            // none is pressed, which would leave the cursor here.
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                if this.focus.is_focused(window) {
                    window.blur(cx);
                    cx.notify();
                }
            }))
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
            // As wide as the text, up to the field's width; beyond that the
            // end stays in view, where typing happens.
            .child(
                div()
                    .min_w(px(0.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(if empty && !focused {
                        div()
                            .flex_none()
                            .text_color(rgb(0x6b7180))
                            .child(self.placeholder.clone())
                    } else {
                        div().flex_none().child(shown)
                    })
                    .when(focused, |text| {
                        text.child(
                            div()
                                .flex_none()
                                .w(px(1.5))
                                .h(px(16.))
                                .ml(px(1.))
                                .bg(rgb(0xe6e8ee)),
                        )
                    }),
            )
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
            .when(self.clearable && !empty, |field| {
                field.child(div().flex_1()).child(
                    div()
                        .id("field-clear")
                        .tip("Clear")
                        .group("field-clear")
                        .flex_none()
                        .size(px(20.))
                        .ml_1()
                        .mr(px(-6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .cursor_pointer()
                        .hover(|button| button.bg(rgb(0x252a36)))
                        .on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.clear(cx);
                            // Ready for new text.
                            window.focus(&this.focus, cx);
                        }))
                        .child(
                            svg()
                                .path(assets::CLOSE)
                                .size(px(14.))
                                .text_color(rgb(0x8b91a1))
                                .group_hover("field-clear", |icon| icon.text_color(rgb(0xe6e8ee))),
                        ),
                )
            })
    }
}
