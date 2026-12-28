//! The text field every form in the app uses, of one line or of several. gpui
//! ships no input widget; this one is meant to behave like the text inputs of
//! a browser: a caret that goes anywhere, selecting with keys and mouse, the
//! clipboard, undo, and scrolling when the text is larger than the field.
//! With several lines, long ones are wrapped.
//!
//! What the keys and the mouse do to the text is decided in `line_edit`;
//! this file draws the result and feeds it events.
//!
//! Text arrives through the platform's text input system (`EntityInputHandler`)
//! rather than raw key events, so dead keys, IME composition and tools that
//! inject text, such as a password manager's auto-type, all work.

use crate::assets;
use crate::keys;
use crate::line_edit::{LineEdit, Motion};
use crate::text::tr;
use crate::text_layout::TextLayout;
use crate::theme::theme;
use crate::tooltip::Tip;
use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, DispatchPhase, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, GlobalElementId,
    InspectorElementId, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, ScrollEvent, SharedString, Style, Task, TextRun, UTF16Selection,
    UnderlineStyle, Window, div, fill, point, prelude::*, px, relative, rgb, rgba, size, svg,
};
use std::ops::Range;
use std::time::Duration;
use unicode_segmentation::UnicodeSegmentation;

const CARET_WIDTH: Pixels = px(1.5);
/// How long the caret is shown and then hidden while nothing happens.
const BLINK: Duration = Duration::from_millis(530);
/// What a hidden password shows for each of its characters.
const BULLET: &str = "•";

pub enum FieldEvent {
    Submit,
    /// Tab was pressed; with shift, `back` is set.
    Tab {
        back: bool,
    },
    /// The text is different now, by typing or otherwise.
    Changed,
}

pub struct TextField {
    edit: LineEdit,
    placeholder: SharedString,
    masked: bool,
    /// Shows a button that empties the field. Escape does the same, and
    /// leaves the field if it is empty already.
    clearable: bool,
    /// How many lines are in view, for a field that may have several.
    lines: Option<usize>,
    pub focus: FocusHandle,
    /// Whether the field had the focus when it was last drawn.
    was_focused: bool,
    /// How far the text is moved to the left, and up, to keep the caret in
    /// view.
    scroll: Point<Pixels>,
    /// How far from the left the caret wants to be while the up and down
    /// keys take it through lines that may be shorter.
    column: Option<Pixels>,
    /// Selecting everything leaves the text where it is rather than
    /// scrolling to the caret at its end.
    follow_caret: bool,
    /// The text as last drawn and where, for turning a mouse position into
    /// a place in the text.
    layout: Option<TextLayout>,
    bounds: Option<Bounds<Pixels>>,
    /// While the mouse button is held: what pressing it selected. Dragging
    /// adds to that.
    drag: Option<Range<usize>>,
    /// Dragging after a double click selects whole words.
    drag_by_word: bool,
    caret_shown: bool,
    blink: Option<Task<()>>,
}

impl EventEmitter<FieldEvent> for TextField {}

impl TextField {
    pub fn new(placeholder: &str, masked: bool, cx: &mut Context<Self>) -> Self {
        Self {
            edit: LineEdit::new(masked),
            placeholder: placeholder.to_string().into(),
            masked,
            clearable: false,
            lines: None,
            focus: cx.focus_handle(),
            was_focused: false,
            scroll: Point::default(),
            column: None,
            follow_caret: true,
            layout: None,
            bounds: None,
            drag: None,
            drag_by_word: false,
            caret_shown: true,
            blink: None,
        }
    }

    pub fn clearable(mut self) -> Self {
        self.clearable = true;
        self
    }

    /// Has room for `lines` lines, and takes any number of them.
    #[allow(dead_code, reason = "the metadata editor will be the first to need it")]
    pub fn with_lines(mut self, lines: usize) -> Self {
        self.edit = LineEdit::with_lines();
        self.lines = Some(lines);
        self
    }

    pub fn text(&self) -> &str {
        self.edit.text()
    }

    /// Puts text into the field without reporting a change.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.edit.set_text(text);
        cx.notify();
    }

    /// Empties the field without reporting a change, for when its text no
    /// longer means anything.
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.set_text("", cx);
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// The caret or the text moved: show the caret and start its blinking
    /// over, as it does not blink while one types.
    fn touched(&mut self, window: &Window, cx: &mut Context<Self>) {
        window.notify_text_input_changed(&self.focus);
        self.column = None;
        self.follow_caret = true;
        self.caret_shown = true;
        self.blink = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK).await;
                let blinked = this.update(cx, |this, cx| {
                    this.caret_shown = !this.caret_shown;
                    cx.notify();
                });
                if blinked.is_err() {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn select_all(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.edit.select_all();
        self.touched(window, cx);
        self.follow_caret = false;
    }

    fn changed(&mut self, changed: bool, cx: &mut Context<Self>) {
        if changed {
            cx.emit(FieldEvent::Changed);
        }
    }

    fn copy(&self, cx: &mut Context<Self>) -> bool {
        // A password never leaves its field.
        let text = self.edit.selected_text();
        if self.masked || text.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
        true
    }

    fn cut(&mut self, cx: &mut Context<Self>) {
        if self.copy(cx) {
            let changed = self.edit.delete_selection();
            self.changed(changed, cx);
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let changed = self.edit.paste(&pasted);
            self.changed(changed, cx);
        }
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        let changed = self.edit.undo();
        self.changed(changed, cx);
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        let changed = self.edit.redo();
        self.changed(changed, cx);
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // While text is being composed, the keys belong to the input method:
        // arrows pick a candidate, enter accepts it.
        if self.edit.marked().is_some() {
            return;
        }
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let mac = cfg!(target_os = "macos");
        // The key for shortcuts. Elsewhere than on the Mac, ctrl with alt is
        // how some keyboards type letters such as ą, so that is left alone.
        let command = if mac {
            modifiers.platform
        } else {
            modifiers.control && !modifiers.alt
        };
        let by_word = if mac {
            modifiers.alt
        } else {
            modifiers.control
        };
        let to_end = mac && modifiers.platform;
        // The Mac's text fields also know a few keys from Emacs.
        let emacs = mac && modifiers.control && !modifiers.platform && !modifiers.alt;
        let shift = modifiers.shift;
        let key = keystroke.key.as_str();

        let motion = match key {
            "left" if to_end => Some(Motion::Start),
            "left" if by_word => Some(Motion::WordLeft),
            "left" => Some(Motion::Left),
            "right" if to_end => Some(Motion::End),
            "right" if by_word => Some(Motion::WordRight),
            "right" => Some(Motion::Right),
            "up" if to_end => Some(Motion::TextStart),
            "down" if to_end => Some(Motion::TextEnd),
            "home" if command => Some(Motion::TextStart),
            "end" if command => Some(Motion::TextEnd),
            "up" | "pageup" if self.lines.is_none() => Some(Motion::Start),
            "down" | "pagedown" if self.lines.is_none() => Some(Motion::End),
            "home" => Some(Motion::Start),
            "end" => Some(Motion::End),
            "a" if emacs => Some(Motion::Start),
            "e" if emacs => Some(Motion::End),
            "b" if emacs => Some(Motion::Left),
            "f" if emacs => Some(Motion::Right),
            _ => None,
        };
        let deletion = match key {
            "backspace" if to_end => Some(Motion::Start),
            "backspace" if by_word => Some(Motion::WordLeft),
            "backspace" => Some(Motion::Left),
            "delete" if !mac && shift => None,
            "delete" if to_end => Some(Motion::End),
            "delete" if by_word => Some(Motion::WordRight),
            "delete" => Some(Motion::Right),
            "h" if emacs => Some(Motion::Left),
            "d" if emacs => Some(Motion::Right),
            "k" if emacs => Some(Motion::End),
            _ => None,
        };

        // Up and down go by the lines on screen, which only their layout
        // knows.
        let page = self.lines.unwrap_or(1) as isize;
        let rows = match key {
            "up" => -1,
            "p" if emacs => -1,
            "down" => 1,
            "n" if emacs => 1,
            "pageup" => -page,
            "pagedown" => page,
            _ => 0,
        };

        if let Some(motion) = motion {
            self.edit.move_by(motion, shift);
        } else if rows != 0 && self.lines.is_some() {
            cx.stop_propagation();
            let column = self.move_by_rows(rows, shift);
            self.touched(window, cx);
            self.column = column;
            return;
        } else if let Some(motion) = deletion {
            let changed = self.edit.delete(motion);
            self.changed(changed, cx);
        } else {
            match key {
                "enter" if self.lines.is_some() => {
                    let changed = self.edit.paste("\n");
                    self.changed(changed, cx);
                }
                "enter" => cx.emit(FieldEvent::Submit),
                "tab" => cx.emit(FieldEvent::Tab { back: shift }),
                "escape" if self.clearable && self.edit.text().is_empty() => window.blur(cx),
                "escape" if self.clearable => {
                    let changed = self.edit.clear();
                    self.changed(changed, cx);
                }
                "a" if command => {
                    cx.stop_propagation();
                    return self.select_all(window, cx);
                }
                "c" if command => {
                    self.copy(cx);
                }
                "x" if command => self.cut(cx),
                "v" if command => self.paste(cx),
                "z" if command && shift => self.redo(cx),
                "z" if command => self.undo(cx),
                "y" if command && !mac => self.redo(cx),
                // The older shortcuts for the clipboard on Windows and Linux.
                "insert" if !mac && command => {
                    self.copy(cx);
                }
                "insert" if !mac && shift => self.paste(cx),
                "delete" if !mac && shift => self.cut(cx),
                // Everything else is left alone, so the platform turns it
                // into text and delivers it through `replace_text_in_range`.
                _ => return,
            }
        }
        cx.stop_propagation();
        self.touched(window, cx);
    }

    /// Moves the caret by so many lines on screen. Returns how far from the
    /// left it would be if they were long enough.
    fn move_by_rows(&mut self, rows: isize, extend: bool) -> Option<Pixels> {
        let layout = self.layout.as_ref()?;
        let place = layout.place(self.edit.caret());
        let column = self.column.unwrap_or(place.x);
        let y = place.y + layout.line_height() * rows as f32;
        let target = if y < px(0.) {
            0
        } else if y >= layout.height() {
            self.edit.text().len()
        } else {
            layout.offset_near(point(column, y))
        };
        self.edit.move_to(target, extend);
        Some(column)
    }

    fn scrolled(&mut self, event: &ScrollEvent, window: &Window, cx: &mut Context<Self>) {
        let (Some(layout), Some(bounds)) = (&self.layout, &self.bounds) else {
            return;
        };
        let lowest = (layout.height() - bounds.size.height).max(px(0.));
        let delta = event.delta.pixel_delta(window.line_height()).y;
        let scroll = (self.scroll.y - delta).clamp(px(0.), lowest);
        if scroll != self.scroll.y {
            self.scroll.y = scroll;
            self.follow_caret = false;
            // At either end the page behind scrolls on.
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.edit.unmark();
        let offset = self.offset_at(event.position);
        let end = self.edit.text().len();
        if event.click_count == 1 && event.modifiers.shift {
            self.edit.move_to(offset, true);
            let anchor = self.edit.anchor();
            self.drag = Some(anchor..anchor);
        } else {
            let pressed = match event.click_count {
                1 => offset..offset,
                2 => self.edit.word_at(offset),
                3 => self.edit.line(offset),
                _ => 0..end,
            };
            self.edit.select(pressed.clone());
            self.drag = Some(pressed);
        }
        self.drag_by_word = event.click_count == 2;
        // Coming in by a click, the field keeps the selection made above.
        self.was_focused = true;
        window.focus(&self.focus, cx);
        self.touched(window, cx);
        self.follow_caret = event.click_count < 3;
    }

    fn mouse_dragged(&mut self, position: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let Some(pressed) = self.drag.clone() else {
            return;
        };
        let offset = self.offset_at(position);
        let reached = if self.drag_by_word {
            self.edit.word_at(offset)
        } else {
            offset..offset
        };
        self.edit.select_spanning(pressed, reached);
        self.touched(window, cx);
    }

    /// The place in the text nearest to a position in the window.
    fn offset_at(&self, position: Point<Pixels>) -> usize {
        let (Some(layout), Some(bounds)) = (&self.layout, &self.bounds) else {
            return 0;
        };
        if self.edit.text().is_empty() {
            return 0;
        }
        let place = position - bounds.origin + self.scroll;
        self.shown_to_offset(layout.offset_near(place))
    }

    /// What the field shows for its text.
    fn shown(&self) -> SharedString {
        if self.masked {
            BULLET
                .repeat(self.edit.text().graphemes(true).count())
                .into()
        } else {
            self.edit.text().to_string().into()
        }
    }

    /// Where an offset into the text is in what the field shows.
    fn offset_to_shown(&self, offset: usize) -> usize {
        if self.masked {
            self.edit.text()[..offset].graphemes(true).count() * BULLET.len()
        } else {
            offset
        }
    }

    fn shown_to_offset(&self, offset: usize) -> usize {
        if self.masked {
            let text = self.edit.text();
            text.grapheme_indices(true)
                .nth(offset / BULLET.len())
                .map_or(text.len(), |(index, _)| index)
        } else {
            offset
        }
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
        let range = self.edit.range_from_utf16(&range_utf16);
        actual_range.replace(self.edit.range_to_utf16(&range));
        Some(self.edit.text()[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.edit.range_to_utf16(&self.edit.selection()),
            reversed: self.edit.reversed(),
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit.select(self.edit.range_from_utf16(&range_utf16));
        self.touched(window, cx);
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.edit.offset_to_utf16(self.edit.text().len()))
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.edit
            .marked()
            .map(|range| self.edit.range_to_utf16(&range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit.unmark();
        self.touched(window, cx);
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16.map(|range| self.edit.range_from_utf16(&range));
        let changed = self.edit.replace(range, new_text);
        self.changed(changed, cx);
        self.touched(window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16.map(|range| self.edit.range_from_utf16(&range));
        let changed = self
            .edit
            .replace_and_mark(range, new_text, new_selected_range_utf16);
        self.changed(changed, cx);
        self.touched(window, cx);
    }

    /// Where a piece of the text is on screen, for the input method to put
    /// its list of candidates next to.
    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        if self.edit.text().is_empty() {
            return Some(bounds);
        }
        let range = self.edit.range_from_utf16(&range_utf16);
        let origin = bounds.origin - self.scroll;
        let start = origin + layout.place(self.offset_to_shown(range.start));
        let end = origin + layout.place(self.offset_to_shown(range.end));
        // What goes over several lines is told of where it starts.
        let right = if end.y > start.y { start.x } else { end.x };
        Some(Bounds::from_corners(
            start,
            point(right, start.y + layout.line_height()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.layout.as_ref()?;
        Some(self.edit.offset_to_utf16(self.offset_at(point)))
    }
}

/// Draws the text of a field with its selection and caret, and takes the
/// text the platform delivers while the field has the focus.
struct FieldText {
    field: Entity<TextField>,
}

struct FieldLayout {
    text: TextLayout,
    /// Where the text starts, left of the field or above it when scrolled.
    origin: Point<Pixels>,
    /// One for each line that has some of it.
    selection: Vec<Bounds<Pixels>>,
    caret: Option<Bounds<Pixels>>,
}

impl Element for FieldText {
    type RequestLayoutState = ();
    type PrepaintState = FieldLayout;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let lines = self.field.read(cx).lines.unwrap_or(1);
        style.size.height = (window.line_height() * lines as f32).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let field = self.field.read(cx);
        let focused = field.focus.is_focused(window);
        let empty = field.edit.text().is_empty();
        let style = window.text_style();
        let (shown, color) = if empty {
            (field.placeholder.clone(), rgb(theme().placeholder).into())
        } else {
            (field.shown(), style.color)
        };
        let run = TextRun {
            len: shown.len(),
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        // Text that is still being composed is underlined.
        let marked = field
            .edit
            .marked()
            .map(|range| field.offset_to_shown(range.start)..field.offset_to_shown(range.end));
        let runs = match marked {
            Some(marked) => [
                TextRun {
                    len: marked.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked.len(),
                    underline: Some(UnderlineStyle {
                        color: Some(color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: shown.len() - marked.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect(),
            None => vec![run],
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        // The caret needs its room at the end of a wrapped line too.
        let wrap = field.lines.map(|_| bounds.size.width - CARET_WIDTH);
        let text = TextLayout::new(shown, font_size, &runs, wrap, window);

        let place_of = |offset: usize| {
            if empty {
                Point::default()
            } else {
                text.place(field.offset_to_shown(offset))
            }
        };
        let selected = field.edit.selection();
        let caret_place = place_of(field.edit.caret());

        // Scroll just far enough to keep the caret inside the field, and
        // never further than the text reaches. Without the focus the field
        // shows its text from the start.
        // Several lines stay scrolled down, to read them.
        let (width, height) = (bounds.size.width, bounds.size.height);
        let line_height = text.line_height();
        let text_width = if empty { px(0.) } else { text.width() };
        let mut scroll = Point::default();
        if focused || field.lines.is_some() {
            scroll = field.scroll;
            if focused && field.follow_caret {
                let (x, y) = (caret_place.x, caret_place.y);
                scroll.x = scroll.x.max(x + CARET_WIDTH - width).min(x);
                scroll.y = scroll.y.max(y + line_height - height).min(y);
            }
            let most = |text: Pixels, room: Pixels| (text - room).max(px(0.));
            scroll.x = scroll.x.min(most(text_width + CARET_WIDTH, width));
            scroll.y = scroll.y.min(most(text.height(), height));
        }
        if !focused {
            scroll.x = px(0.);
        }

        // The caret and the selection are as tall as the letters with
        // their ascenders and descenders, not as the whole line.
        let origin = bounds.origin - scroll;
        let tall = text.letter_height();
        let inset = point(px(0.), (line_height - tall) / 2.);
        let selection = if focused && !selected.is_empty() {
            let shown = field.offset_to_shown(selected.start)..field.offset_to_shown(selected.end);
            let spans = text.spans(shown).into_iter();
            spans
                .map(|(place, width)| Bounds::new(origin + place + inset, size(width, tall)))
                .collect()
        } else {
            Vec::new()
        };
        let caret =
            (focused && selected.is_empty() && field.caret_shown && window.is_window_active())
                .then(|| Bounds::new(origin + caret_place + inset, size(CARET_WIDTH, tall)));

        FieldLayout {
            text,
            origin,
            selection,
            caret,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        layout: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.field.read(cx).focus.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.field.clone()),
            cx,
        );
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for selection in &layout.selection {
                window.paint_quad(fill(*selection, rgba(theme().selection)));
            }
            layout.text.paint(layout.origin, window, cx);
            if let Some(caret) = layout.caret {
                window.paint_quad(fill(caret, rgb(theme().text)));
            }
        });

        let scroll = bounds.origin - layout.origin;
        let dragging = self.field.update(cx, |field, _| {
            field.layout = Some(layout.text.clone());
            field.bounds = Some(bounds);
            field.scroll = scroll;
            field.drag.is_some()
        });
        // A drag goes on when the pointer leaves the field, so it is
        // followed across the whole window rather than over the field only.
        if dragging {
            let field = self.field.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble {
                    field.update(cx, |field, cx| {
                        if event.pressed_button == Some(MouseButton::Left) {
                            field.mouse_dragged(event.position, window, cx);
                        } else {
                            // The button was let go where no event told us.
                            field.drag = None;
                        }
                    });
                }
            });
            let field = self.field.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                    field.update(cx, |field, cx| {
                        field.drag = None;
                        cx.notify();
                    });
                }
            });
        }
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        if focused && !self.was_focused {
            // Coming in by the keyboard selects everything, ready to be
            // typed over. A longer text is more likely added to.
            if self.lines.is_none() {
                self.select_all(window, cx);
            } else {
                self.touched(window, cx);
            }
        } else if !focused && self.was_focused {
            self.edit.unmark();
            self.drag = None;
            self.blink = None;
        }
        self.was_focused = focused;
        let empty = self.edit.text().is_empty();
        div()
            .id("field")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            // The same from the Mac's Edit menu, whose shortcuts also
            // arrive this way rather than as keys.
            .on_action(cx.listener(|this, _: &keys::Undo, window, cx| {
                this.undo(cx);
                this.touched(window, cx);
            }))
            .on_action(cx.listener(|this, _: &keys::Redo, window, cx| {
                this.redo(cx);
                this.touched(window, cx);
            }))
            .on_action(cx.listener(|this, _: &keys::Cut, window, cx| {
                this.cut(cx);
                this.touched(window, cx);
            }))
            .on_action(cx.listener(|this, _: &keys::Copy, _, cx| {
                this.copy(cx);
            }))
            .on_action(cx.listener(|this, _: &keys::Paste, window, cx| {
                this.paste(cx);
                this.touched(window, cx);
            }))
            .on_action(cx.listener(|this, _: &keys::SelectAll, window, cx| {
                this.select_all(window, cx);
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            // gpui keeps the focus where it is when something that takes
            // none is pressed, which would leave the cursor here.
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                if this.focus.is_focused(window) {
                    window.blur(cx);
                    cx.notify();
                }
            }))
            .map(|field| match self.lines {
                None => field.h(px(34.)),
                Some(_) => field.py_2().on_scroll(
                    cx.listener(|this, event, window, cx| this.scrolled(event, window, cx)),
                ),
            })
            .px_3()
            .flex()
            .items_center()
            .rounded_md()
            .bg(rgb(theme().field))
            .border_1()
            .border_color(rgb(if focused {
                theme().accent
            } else {
                theme().field_border
            }))
            .cursor_text()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(FieldText { field: cx.entity() }),
            )
            .when(self.clearable && !empty, |field| {
                field.child(
                    div()
                        .id("field-clear")
                        .tip(tr("Clear"))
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
                        .hover(|button| button.bg(rgb(theme().hover)))
                        // Pressing the button is not a click into the text.
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            let changed = this.edit.clear();
                            this.changed(changed, cx);
                            // Ready for new text.
                            window.focus(&this.focus, cx);
                        }))
                        .child(
                            svg()
                                .path(assets::CLOSE)
                                .size(px(14.))
                                .text_color(rgb(theme().muted))
                                .group_hover("field-clear", |icon| {
                                    icon.text_color(rgb(theme().text))
                                }),
                        ),
                )
            })
    }
}
