//! Text that can only be read, but selected with the mouse and copied. gpui
//! has no such thing. A selection runs through all the pieces of text that
//! are shown together, as on a web page.

use crate::line_edit::LineEdit;
use crate::theme::theme;
use gpui::{
    HighlightStyle, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, SharedString,
    StyledText, TextLayout, px, rgba,
};
use std::cell::RefCell;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// The room below the first piece, a title that stays while the rest is
/// scrolled away under it.
const TITLE_GAP: Pixels = px(16.);

/// A place in the text: the number of the piece and the offset in it.
type Mark = (usize, usize);

struct Piece {
    text: SharedString,
    layout: TextLayout,
    /// What stands between it and the next one when both are copied.
    end: &'static str,
}

#[derive(Default)]
pub(super) struct Selectable {
    /// In reading order, as last drawn. The first is the title.
    pieces: RefCell<Vec<Piece>>,
    /// Where the selection was begun and where it was drawn to.
    marks: Option<(Mark, Mark)>,
    dragging: bool,
}

impl Selectable {
    /// Forgets the pieces, which are about to be drawn again.
    pub(super) fn begin(&self) {
        self.pieces.borrow_mut().clear();
    }

    /// Selects nothing, for what is shown is another text now.
    pub(super) fn clear(&mut self) {
        self.marks = None;
        self.dragging = false;
    }

    /// The next piece of the text.
    pub(super) fn piece(&self, text: impl Into<SharedString>, end: &'static str) -> StyledText {
        let text = text.into();
        let mut pieces = self.pieces.borrow_mut();
        let selected = self.selected_in(pieces.len(), &text);
        let mut styled = StyledText::new(text.clone());
        if !selected.is_empty() {
            let style = HighlightStyle {
                background_color: Some(rgba(theme().selection).into()),
                ..HighlightStyle::default()
            };
            styled = styled.with_highlights([(selected, style)]);
        }
        let layout = styled.layout().clone();
        pieces.push(Piece { text, layout, end });
        styled
    }

    /// What is selected of the piece with this number.
    fn selected_in(&self, index: usize, text: &str) -> Range<usize> {
        let Some((from, to)) = self.marks else {
            return 0..0;
        };
        let (first, last) = (from.min(to), from.max(to));
        if index < first.0 || index > last.0 {
            return 0..0;
        }
        let start = if index == first.0 { first.1 } else { 0 };
        let end = if index == last.0 { last.1 } else { text.len() };
        // One that is cut short on screen has offsets of its own.
        text.floor_char_boundary(start)..text.floor_char_boundary(end)
    }

    /// The selected text, or `None` if nothing is selected.
    pub(super) fn selected(&self) -> Option<String> {
        let mut selected = String::new();
        let mut gap = "";
        for (index, piece) in self.pieces.borrow().iter().enumerate() {
            let range = self.selected_in(index, &piece.text);
            if !range.is_empty() {
                selected.push_str(gap);
                selected.push_str(&piece.text[range]);
                gap = piece.end;
            }
        }
        (!selected.is_empty()).then_some(selected)
    }

    pub(super) fn select_all(&mut self) {
        let end = self.pieces.borrow().last().map(|piece| piece.text.len());
        if let Some(end) = end {
            let last = self.pieces.borrow().len() - 1;
            self.marks = Some(((0, 0), (last, end)));
        }
    }

    /// The left button went down: once to begin a selection, twice for the
    /// word and three times for the whole piece there.
    pub(super) fn press(&mut self, event: &MouseDownEvent) {
        let Some(mark) = self.nearest(event.position) else {
            return;
        };
        self.dragging = event.click_count == 1;
        let begun = self.marks.map(|(from, _)| from);
        self.marks = Some(match event.click_count {
            1 if event.modifiers.shift => (begun.unwrap_or(mark), mark),
            1 => (mark, mark),
            clicks => {
                let pieces = self.pieces.borrow();
                let text = &pieces[mark.0].text;
                let range = match clicks {
                    2 => word_at(text, mark.1),
                    _ => 0..text.len(),
                };
                ((mark.0, range.start), (mark.0, range.end))
            }
        });
    }

    /// The pointer moved. Says whether that changed the selection.
    pub(super) fn drag(&mut self, event: &MouseMoveEvent) -> bool {
        // The button may have been let go outside the window.
        self.dragging &= event.pressed_button == Some(MouseButton::Left);
        if !self.dragging {
            return false;
        }
        let (Some(mark), Some((_, to))) = (self.nearest(event.position), &mut self.marks) else {
            return false;
        };
        std::mem::replace(to, mark) != mark
    }

    fn nearest(&self, place: Point<Pixels>) -> Option<Mark> {
        let pieces = self.pieces.borrow();
        let title = pieces.first()?.layout.bounds();
        let title_only = pieces.len() == 1 || place.y < title.bottom() + TITLE_GAP;
        let among = if title_only { 0..1 } else { 1..pieces.len() };
        let away = |from: Pixels, to: Pixels, at: Pixels| (from - at).max(at - to).max(px(0.));
        // The row counts first, and then what is closest on it.
        let distance = |index: usize| {
            let bounds = pieces[index].layout.bounds();
            let down = away(bounds.top(), bounds.bottom(), place.y);
            (down, away(bounds.left(), bounds.right(), place.x))
        };
        let index = among.min_by(|a, b| distance(*a).partial_cmp(&distance(*b)).unwrap())?;
        Some((index, offset_near(&pieces[index], place)))
    }
}

/// The offset between two characters that is nearest to `place`.
fn offset_near(piece: &Piece, place: Point<Pixels>) -> usize {
    let layout = &piece.layout;
    let bounds = layout.bounds();
    // Above or below, it goes by the first or the last row.
    let inside = px(1.);
    let lowest = (bounds.bottom() - inside).max(bounds.top());
    let place = Point {
        x: place.x.max(bounds.left()),
        y: place.y.clamp(bounds.top(), lowest),
    };
    let offset = match layout.index_for_position(place) {
        Ok(offset) => offset,
        Err(offset) => return offset.min(piece.text.len()),
    };
    // It is the character under the pointer. Past its middle, the place
    // behind it is closer, if that is on the same row.
    let Some(character) = piece
        .text
        .get(offset..)
        .and_then(|t| t.graphemes(true).next())
    else {
        return offset;
    };
    let next = offset + character.len();
    let at = |offset| layout.position_for_index(offset);
    match (at(offset), at(next)) {
        (Some(left), Some(right))
            if left.y == right.y && place.x > left.x + (right.x - left.x) / 2. =>
        {
            next
        }
        _ => offset,
    }
}

fn word_at(text: &str, offset: usize) -> Range<usize> {
    let mut edit = LineEdit::new(false);
    edit.paste(text);
    edit.word_at(text.floor_char_boundary(offset))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown() -> Selectable {
        let text = Selectable::default();
        for (piece, end) in [
            ("Amber Tide", "\n\n"),
            ("Path", ": "),
            ("/films/Ämber.mkv", "\n"),
            ("Size", ": "),
            ("4.4 GB", "\n"),
        ] {
            text.piece(piece, end);
        }
        text
    }

    #[test]
    fn copies_what_is_between_the_marks() {
        let mut text = shown();
        assert_eq!(text.selected(), None);
        text.marks = Some(((2, 1), (2, 6)));
        assert_eq!(text.selected().unwrap(), "films");
        // Drawn upwards, over several pieces.
        text.marks = Some(((4, 3), (2, 7)));
        assert_eq!(text.selected().unwrap(), "Ämber.mkv\nSize: 4.4");
        // Nothing of the first piece: no colon either.
        text.marks = Some(((1, 4), (2, 6)));
        assert_eq!(text.selected().unwrap(), "/films");
        // In the middle of a character.
        text.marks = Some(((2, 0), (2, 8)));
        assert_eq!(text.selected().unwrap(), "/films/");
    }

    #[test]
    fn copies_everything() {
        let mut text = shown();
        text.select_all();
        assert_eq!(
            text.selected().unwrap(),
            "Amber Tide\n\nPath: /films/Ämber.mkv\nSize: 4.4 GB"
        );
        text.clear();
        assert_eq!(text.selected(), None);
    }

    #[test]
    fn finds_words() {
        assert_eq!(word_at("two words", 5), 4..9);
    }
}
