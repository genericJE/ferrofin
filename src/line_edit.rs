//! The text of a field together with its caret, selection and undo history. Nothing in here draws or knows about the window, so all of
//! it can be tested.
//!
//! Offsets are bytes into the text. The caret and both ends of the selection
//! always sit between two grapheme clusters, so a letter with its accents or
//! an emoji made of several code points is never cut in half.

use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// Where a key moves the caret to, or how far it deletes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    /// Of the line, which is all there is unless the field has several.
    Start,
    End,
    TextStart,
    TextEnd,
}

/// What an edit was, so that a run of typing is undone in one step.
#[derive(Clone, Copy, PartialEq)]
enum EditKind {
    Typing,
    Deleting,
    /// Never joined with the edit before it: pasting, cutting, clearing.
    Other,
}

struct Snapshot {
    text: String,
    anchor: usize,
    caret: usize,
}

const HISTORY: usize = 200;

pub struct LineEdit {
    text: String,
    /// The end of the selection that stays put while the caret moves. Equal
    /// to the caret when nothing is selected.
    anchor: usize,
    caret: usize,
    /// Text still being composed with a dead key or an input method.
    marked: Option<Range<usize>>,
    /// Treats the whole text as one word, so that moving by word through a
    /// hidden password does not give away where its words end.
    one_word: bool,
    /// Keeps line breaks, which are left out otherwise.
    many_lines: bool,
    /// Whether moving right by a word stops in front of the next word, as
    /// Windows does, rather than behind the current one.
    word_right_to_start: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last_edit: Option<EditKind>,
}

impl LineEdit {
    pub fn new(one_word: bool) -> Self {
        Self {
            text: String::new(),
            anchor: 0,
            caret: 0,
            marked: None,
            one_word,
            many_lines: false,
            word_right_to_start: cfg!(target_os = "windows"),
            undo: Vec::new(),
            redo: Vec::new(),
            last_edit: None,
        }
    }

    /// A text of any number of lines.
    pub fn with_lines() -> Self {
        Self {
            many_lines: true,
            ..Self::new(false)
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Text as this can hold it: tabs and other control characters are left
    /// out, and line breaks too unless there may be several lines.
    fn clean(&self, text: &str) -> String {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        text.chars()
            .filter(|c| !c.is_control() || (self.many_lines && *c == '\n'))
            .collect()
    }

    /// Puts new text in place from outside, with the caret behind it. There
    /// is nothing to undo afterwards.
    pub fn set_text(&mut self, text: &str) {
        self.text = self.clean(text);
        self.anchor = self.text.len();
        self.caret = self.text.len();
        self.marked = None;
        self.undo.clear();
        self.redo.clear();
        self.last_edit = None;
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    /// The end of the selection that the caret is not at.
    pub fn anchor(&self) -> usize {
        self.anchor
    }

    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    /// Whether the caret is at the front of the selection.
    pub fn reversed(&self) -> bool {
        self.caret < self.anchor
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection()]
    }

    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    pub fn unmark(&mut self) {
        self.marked = None;
    }

    // Moving and selecting.

    /// Moves the caret to `offset`. With `extend`, the other end of the
    /// selection stays where it is.
    pub fn move_to(&mut self, offset: usize, extend: bool) {
        self.caret = self.snap(offset);
        if !extend {
            self.anchor = self.caret;
        }
        self.last_edit = None;
    }

    pub fn move_by(&mut self, motion: Motion, extend: bool) {
        let selection = self.selection();
        let target = match motion {
            // Without shift, an arrow key only lets go of the selection and
            // leaves the caret at that end of it.
            Motion::Left if !extend && !selection.is_empty() => selection.start,
            Motion::Right if !extend && !selection.is_empty() => selection.end,
            _ => self.target(motion),
        };
        self.move_to(target, extend);
    }

    pub fn select_all(&mut self) {
        self.select(0..self.text.len());
    }

    /// Selects `range`, with the caret at its end.
    pub fn select(&mut self, range: Range<usize>) {
        self.anchor = self.snap(range.start);
        self.caret = self.snap(range.end);
        self.last_edit = None;
    }

    /// Selects from `fixed` to wherever `moving` reaches beyond it, for
    /// dragging: what the press selected stays selected, and the caret is
    /// at the end the pointer is on.
    pub fn select_spanning(&mut self, fixed: Range<usize>, moving: Range<usize>) {
        if moving.start < fixed.start {
            self.anchor = self.snap(fixed.end);
            self.caret = self.snap(moving.start);
        } else {
            self.anchor = self.snap(fixed.start);
            self.caret = self.snap(moving.end.max(fixed.end));
        }
        self.last_edit = None;
    }

    /// The word, or the run of spaces or punctuation, around `offset`.
    pub fn word_at(&self, offset: usize) -> Range<usize> {
        if self.one_word {
            return 0..self.text.len();
        }
        let mut last = 0..0;
        for piece in self.pieces() {
            last = piece;
            if offset < last.end {
                break;
            }
        }
        last
    }

    fn target(&self, motion: Motion) -> usize {
        match motion {
            Motion::Left => self.previous_boundary(self.caret),
            Motion::Right => self.next_boundary(self.caret),
            Motion::WordLeft => self.word_left(self.caret),
            Motion::WordRight => self.word_right(self.caret),
            Motion::Start => self.line(self.caret).start,
            Motion::End => self.line(self.caret).end,
            Motion::TextStart => 0,
            Motion::TextEnd => self.text.len(),
        }
    }

    /// The line around `offset`, without the break at its end.
    pub fn line(&self, offset: usize) -> Range<usize> {
        let start = self.text[..offset].rfind('\n').map_or(0, |at| at + 1);
        let end = self.text[offset..].find('\n');
        start..end.map_or(self.text.len(), |at| offset + at)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.text[..offset]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.text[offset..]
            .graphemes(true)
            .next()
            .map_or(self.text.len(), |grapheme| offset + grapheme.len())
    }

    /// The nearest place at or before `offset` that the caret may be in.
    fn snap(&self, offset: usize) -> usize {
        if offset >= self.text.len() {
            return self.text.len();
        }
        self.text
            .grapheme_indices(true)
            .map(|(index, _)| index)
            .take_while(|index| *index <= offset)
            .last()
            .unwrap_or(0)
    }

    /// The text cut into words and the runs of spaces or punctuation
    /// between them. The rules of Unicode decide where words end, except
    /// that they keep "example.com" and "10:30" whole, where a field for an
    /// address is better served by stopping at each dot and colon.
    fn pieces(&self) -> Vec<Range<usize>> {
        let splits = |c: char| c.is_ascii_punctuation() && c != '\'' && c != '_';
        let mut pieces = Vec::new();
        for (start, word) in self.text.split_word_bound_indices() {
            let mut piece_start = 0;
            let mut previous = None;
            for (index, c) in word.char_indices() {
                if previous.is_some_and(|previous| previous != splits(c)) {
                    pieces.push(start + piece_start..start + index);
                    piece_start = index;
                }
                previous = Some(splits(c));
            }
            pieces.push(start + piece_start..start + word.len());
        }
        pieces
    }

    /// The pieces that are words.
    fn words(&self) -> impl DoubleEndedIterator<Item = Range<usize>> {
        let text = &self.text;
        self.pieces()
            .into_iter()
            .filter(move |piece| text[piece.clone()].chars().any(char::is_alphanumeric))
    }

    fn word_left(&self, offset: usize) -> usize {
        if self.one_word {
            return 0;
        }
        self.words()
            .rev()
            .find(|word| word.start < offset)
            .map_or(0, |word| word.start)
    }

    fn word_right(&self, offset: usize) -> usize {
        let end = self.text.len();
        if self.one_word {
            return end;
        }
        if self.word_right_to_start {
            self.words()
                .find(|word| word.start > offset)
                .map_or(end, |word| word.start)
        } else {
            self.words()
                .find(|word| word.end > offset)
                .map_or(end, |word| word.end)
        }
    }

    // Changing the text. Each of these says whether anything changed.

    /// Puts pasted text in place of the selection.
    pub fn paste(&mut self, text: &str) -> bool {
        self.edit(EditKind::Other, self.selection(), &self.clean(text))
    }

    /// Removes the selection, or without one, what lies between the caret
    /// and where `motion` would take it.
    pub fn delete(&mut self, motion: Motion) -> bool {
        let selection = self.selection();
        if !selection.is_empty() {
            return self.edit(EditKind::Other, selection, "");
        }
        let target = self.target(motion);
        let range = target.min(self.caret)..target.max(self.caret);
        self.edit(EditKind::Deleting, range, "")
    }

    /// Removes the selection, as cutting does.
    pub fn delete_selection(&mut self) -> bool {
        self.edit(EditKind::Other, self.selection(), "")
    }

    pub fn clear(&mut self) -> bool {
        self.edit(EditKind::Other, 0..self.text.len(), "")
    }

    /// Text arriving from the platform's input system: it replaces `range`,
    /// or else what is being composed, or else the selection.
    pub fn replace(&mut self, range: Option<Range<usize>>, text: &str) -> bool {
        let range = self.input_range(range);
        self.marked = None;
        self.edit(EditKind::Typing, range, &self.clean(text))
    }

    /// Like `replace`, but the new text is still being composed. `selected`
    /// is the part of the new text to select, in UTF-16 units.
    pub fn replace_and_mark(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
    ) -> bool {
        let range = self.input_range(range);
        let text = self.clean(text);
        let changed = self.edit(EditKind::Typing, range.clone(), &text);
        self.marked = (!text.is_empty()).then(|| range.start..range.start + text.len());
        if let Some(selected) = selected {
            self.anchor = range.start + utf16_to_byte(&text, selected.start);
            self.caret = range.start + utf16_to_byte(&text, selected.end);
        }
        changed
    }

    fn input_range(&self, range: Option<Range<usize>>) -> Range<usize> {
        range
            .or(self.marked.clone())
            .unwrap_or_else(|| self.selection())
    }

    fn edit(&mut self, kind: EditKind, range: Range<usize>, new_text: &str) -> bool {
        if range.is_empty() && new_text.is_empty() {
            return false;
        }
        if kind == EditKind::Other || self.last_edit != Some(kind) {
            self.undo.push(self.snapshot());
            if self.undo.len() > HISTORY {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.text.replace_range(range.clone(), new_text);
        self.caret = range.start + new_text.len();
        self.anchor = self.caret;
        self.last_edit = Some(kind);
        true
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            anchor: self.anchor,
            caret: self.caret,
        }
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.text = snapshot.text;
        self.anchor = snapshot.anchor;
        self.caret = snapshot.caret;
        self.marked = None;
        self.last_edit = None;
    }

    pub fn undo(&mut self) -> bool {
        let Some(snapshot) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.snapshot());
        self.restore(snapshot);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(snapshot) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.snapshot());
        self.restore(snapshot);
        true
    }

    // The platform's input system counts in UTF-16 units.

    pub fn offset_to_utf16(&self, offset: usize) -> usize {
        self.text[..offset].encode_utf16().count()
    }

    pub fn utf16_to_offset(&self, offset: usize) -> usize {
        utf16_to_byte(&self.text, offset)
    }

    pub fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    pub fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.utf16_to_offset(range.start)..self.utf16_to_offset(range.end)
    }
}

fn utf16_to_byte(text: &str, offset: usize) -> usize {
    let mut units = 0;
    for (index, ch) in text.char_indices() {
        if units >= offset {
            return index;
        }
        units += ch.len_utf16();
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAMILY: &str = "👨‍👩‍👧";
    const FLAG: &str = "🇩🇪";

    fn edit(text: &str) -> LineEdit {
        let mut edit = LineEdit::new(false);
        edit.set_text(text);
        edit.word_right_to_start = false;
        edit
    }

    fn at(text: &str, caret: usize) -> LineEdit {
        let mut edit = edit(text);
        edit.move_to(caret, false);
        edit
    }

    /// The caret after each press of `motion` until it stops moving.
    fn stops(mut edit: LineEdit, motion: Motion) -> Vec<usize> {
        let mut stops = Vec::new();
        loop {
            let before = edit.caret();
            edit.move_by(motion, false);
            if edit.caret() == before {
                return stops;
            }
            stops.push(edit.caret());
        }
    }

    #[test]
    fn set_text_puts_the_caret_at_the_end() {
        let edit = edit("abc");
        assert_eq!(edit.caret(), 3);
        assert_eq!(edit.selection(), 3..3);
    }

    #[test]
    fn arrows_step_over_whole_characters() {
        // u with umlaut as two bytes, e with a combining accent, a family
        // emoji joined from three, a flag from two, a CJK character.
        let text = format!("ü-e\u{301}-{FAMILY}-{FLAG}-語");
        let right = stops(at(&text, 0), Motion::Right);
        let mut expected = Vec::new();
        let mut offset = 0;
        for part in ["ü", "-", "e\u{301}", "-", FAMILY, "-", FLAG, "-", "語"] {
            offset += part.len();
            expected.push(offset);
        }
        assert_eq!(right, expected);

        let mut left = stops(edit(&text), Motion::Left);
        left.reverse();
        expected.pop();
        expected.insert(0, 0);
        assert_eq!(left, expected);
    }

    #[test]
    fn the_caret_never_lands_inside_a_character() {
        let mut edit = edit(&format!("a{FAMILY}b"));
        edit.move_to(3, false);
        assert_eq!(edit.caret(), 1);
        edit.move_to(1 + FAMILY.len(), false);
        assert_eq!(edit.caret(), 1 + FAMILY.len());
        edit.move_to(1000, false);
        assert_eq!(edit.caret(), edit.text().len());
    }

    #[test]
    fn start_and_end() {
        let mut edit = at("hello", 2);
        edit.move_by(Motion::End, false);
        assert_eq!(edit.caret(), 5);
        edit.move_by(Motion::Start, false);
        assert_eq!(edit.caret(), 0);
    }

    #[test]
    fn words_to_the_left() {
        let text = "foo.bar  baz-qux";
        assert_eq!(stops(edit(text), Motion::WordLeft), [13, 9, 4, 0]);
    }

    #[test]
    fn words_to_the_right_stop_behind_each_word() {
        let text = "foo.bar  baz-qux";
        assert_eq!(stops(at(text, 0), Motion::WordRight), [3, 7, 12, 16]);
    }

    #[test]
    fn words_to_the_right_stop_before_each_word_on_windows() {
        let mut edit = at("foo.bar  baz-qux", 0);
        edit.word_right_to_start = true;
        assert_eq!(stops(edit, Motion::WordRight), [4, 9, 13, 16]);
    }

    #[test]
    fn words_in_text_with_wide_characters() {
        let text = "größe naïve 日本 👍 ok";
        let ends: Vec<usize> = ["größe", " naïve", " 日", "本", " 👍 ok"]
            .iter()
            .scan(0, |offset, part| {
                *offset += part.len();
                Some(*offset)
            })
            .collect();
        assert_eq!(stops(at(text, 0), Motion::WordRight), ends);
        let left = stops(edit(text), Motion::WordLeft);
        assert_eq!(left.last(), Some(&0));
        assert!(left.iter().all(|offset| text.is_char_boundary(*offset)));
    }

    #[test]
    fn a_trailing_space_is_skipped_on_the_way_left() {
        assert_eq!(stops(edit("one two "), Motion::WordLeft), [4, 0]);
    }

    #[test]
    fn a_password_is_one_word() {
        let mut edit = LineEdit::new(true);
        edit.set_text("open sesame now");
        edit.move_to(7, false);
        assert_eq!(edit.word_at(7), 0..15);
        edit.move_by(Motion::WordLeft, false);
        assert_eq!(edit.caret(), 0);
        edit.move_by(Motion::WordRight, false);
        assert_eq!(edit.caret(), 15);
    }

    #[test]
    fn word_at_an_offset() {
        let edit = edit("foo  bär!");
        assert_eq!(edit.word_at(0), 0..3);
        assert_eq!(edit.word_at(2), 0..3);
        assert_eq!(edit.word_at(3), 3..5);
        assert_eq!(edit.word_at(6), 5..9);
        // Behind the last character: the last piece.
        assert_eq!(edit.word_at(10), 9..10);
        assert_eq!(LineEdit::new(false).word_at(0), 0..0);
    }

    #[test]
    fn addresses_stop_at_dots_and_colons() {
        let text = "http://192.168.1.10:8096";
        assert_eq!(
            stops(at(text, 0), Motion::WordRight),
            [4, 10, 14, 16, 19, 24]
        );
        let edit = edit(text);
        assert_eq!(edit.word_at(8), 7..10);
        assert_eq!(edit.word_at(5), 5..6);
        // An apostrophe stays inside its word.
        assert_eq!(self::edit("don't stop").word_at(1), 0..5);
    }

    #[test]
    fn shift_extends_and_can_cross_over() {
        let mut edit = at("abcdef", 3);
        edit.move_by(Motion::Right, true);
        edit.move_by(Motion::Right, true);
        assert_eq!(edit.selection(), 3..5);
        assert!(!edit.reversed());
        assert_eq!(edit.selected_text(), "de");
        for _ in 0..4 {
            edit.move_by(Motion::Left, true);
        }
        assert_eq!(edit.selection(), 1..3);
        assert!(edit.reversed());
        edit.move_by(Motion::Start, true);
        assert_eq!(edit.selection(), 0..3);
        edit.move_by(Motion::End, true);
        assert_eq!(edit.selection(), 3..6);
    }

    #[test]
    fn shift_with_words() {
        let mut edit = at("one two three", 5);
        edit.move_by(Motion::WordRight, true);
        assert_eq!(edit.selected_text(), "wo");
        edit.move_by(Motion::WordRight, true);
        assert_eq!(edit.selected_text(), "wo three");
        edit.move_by(Motion::WordLeft, true);
        assert_eq!(edit.selected_text(), "wo ");
    }

    #[test]
    fn an_arrow_lets_go_of_the_selection_at_that_end() {
        let mut edit = at("abcdef", 1);
        edit.move_to(4, true);
        edit.move_by(Motion::Left, false);
        assert_eq!(edit.selection(), 1..1);

        edit.move_to(4, true);
        edit.move_by(Motion::Right, false);
        assert_eq!(edit.selection(), 4..4);

        // Also when the selection was made right to left.
        edit.move_to(1, true);
        edit.move_by(Motion::Right, false);
        assert_eq!(edit.selection(), 4..4);
    }

    #[test]
    fn select_all_and_select() {
        let mut edit = at("héllo", 2);
        edit.select_all();
        assert_eq!(edit.selection(), 0..6);
        assert_eq!(edit.caret(), 6);
        edit.select(1..3);
        assert_eq!(edit.selected_text(), "é");
    }

    #[test]
    fn dragging_keeps_what_the_press_selected() {
        let mut edit = edit("one two three");
        // Pressed on "two", dragged into "three".
        edit.select_spanning(4..7, 8..13);
        assert_eq!(edit.selection(), 4..13);
        assert_eq!(edit.caret(), 13);
        // Dragged back into "one".
        edit.select_spanning(4..7, 0..3);
        assert_eq!(edit.selection(), 0..7);
        assert_eq!(edit.caret(), 0);
        // Back on the word itself.
        edit.select_spanning(4..7, 4..7);
        assert_eq!(edit.selection(), 4..7);
        // By character: the press selected nothing.
        edit.select_spanning(5..5, 2..2);
        assert_eq!(edit.selection(), 2..5);
        assert!(edit.reversed());
    }

    #[test]
    fn typing_goes_in_at_the_caret() {
        let mut edit = at("held", 3);
        assert!(edit.replace(None, "l"));
        assert_eq!(edit.text(), "helld");
        assert_eq!(edit.caret(), 4);
        edit.replace(None, "ö");
        assert_eq!(edit.text(), "hellöd");
        assert_eq!(edit.caret(), 6);
    }

    #[test]
    fn typing_and_pasting_replace_the_selection() {
        let mut edit = edit("one two three");
        edit.select(4..7);
        edit.replace(None, "2");
        assert_eq!(edit.text(), "one 2 three");
        assert_eq!(edit.selection(), 5..5);

        edit.select(0..3);
        edit.paste("1️⃣");
        assert_eq!(edit.text(), "1️⃣ 2 three");
        assert_eq!(edit.caret(), "1️⃣".len());
    }

    #[test]
    fn line_breaks_and_tabs_are_left_out() {
        let mut edit = edit("");
        edit.paste("one\r\ntwo\tthree\n");
        assert_eq!(edit.text(), "onetwothree");
        assert!(!edit.paste("\n"));
    }

    #[test]
    fn several_lines() {
        let mut edit = LineEdit::with_lines();
        edit.set_text("one\r\ntwo\tb\n\nthree");
        assert_eq!(edit.text(), "one\ntwob\n\nthree");
        edit.move_to(6, false);
        assert_eq!(edit.line(6), 4..8);
        edit.move_by(Motion::Start, false);
        assert_eq!(edit.caret(), 4);
        edit.move_by(Motion::End, true);
        assert_eq!(edit.selected_text(), "twob");
        // An empty line.
        assert_eq!(edit.line(9), 9..9);
        edit.move_to(9, false);
        edit.move_by(Motion::End, false);
        assert_eq!(edit.caret(), 9);
        edit.move_by(Motion::TextEnd, false);
        assert_eq!(edit.caret(), edit.text().len());
        edit.move_by(Motion::TextStart, false);
        assert_eq!(edit.caret(), 0);
        // Joining two lines, and taking that back.
        edit.move_to(3, false);
        assert!(edit.delete(Motion::Right));
        assert_eq!(edit.text(), "onetwob\n\nthree");
        edit.undo();
        edit.replace(None, "\n");
        assert_eq!(edit.text(), "one\n\ntwob\n\nthree");
    }

    #[test]
    fn backspace_and_delete_take_whole_characters() {
        let text = format!("aü{FAMILY}e\u{301}{FLAG}z");
        let mut edit = at(&text, 3 + FAMILY.len());
        assert!(edit.delete(Motion::Left));
        assert_eq!(edit.text(), format!("aüe\u{301}{FLAG}z"));
        assert!(edit.delete(Motion::Left));
        assert_eq!(edit.text(), format!("ae\u{301}{FLAG}z"));
        assert_eq!(edit.caret(), 1);
        assert!(edit.delete(Motion::Right));
        assert_eq!(edit.text(), format!("a{FLAG}z"));
        assert!(edit.delete(Motion::Right));
        assert_eq!(edit.text(), "az");
        assert_eq!(edit.caret(), 1);
    }

    #[test]
    fn nothing_to_delete_at_the_ends() {
        let mut edit = at("ab", 0);
        assert!(!edit.delete(Motion::Left));
        assert!(!edit.delete(Motion::WordLeft));
        edit.move_by(Motion::End, false);
        assert!(!edit.delete(Motion::Right));
        assert!(!edit.delete(Motion::End));
        assert_eq!(edit.text(), "ab");
    }

    #[test]
    fn deleting_by_word_and_to_the_ends() {
        let mut edit = at("größe naïve süß", "größe naï".len());
        assert!(edit.delete(Motion::WordLeft));
        assert_eq!(edit.text(), "größe ve süß");
        assert!(edit.delete(Motion::WordRight));
        assert_eq!(edit.text(), "größe  süß");
        assert!(edit.delete(Motion::Start));
        assert_eq!(edit.text(), " süß");
        assert_eq!(edit.caret(), 0);
        assert!(edit.delete(Motion::End));
        assert_eq!(edit.text(), "");
    }

    #[test]
    fn deleting_with_a_selection_removes_only_that() {
        for motion in [Motion::Left, Motion::Right, Motion::WordLeft, Motion::End] {
            let mut edit = edit("one two three");
            edit.select(4..8);
            assert!(edit.delete(motion));
            assert_eq!(edit.text(), "one three");
            assert_eq!(edit.selection(), 4..4);
        }
    }

    #[test]
    fn cutting_and_clearing() {
        let mut edit = edit("one two");
        assert!(!edit.delete_selection());
        edit.select(0..4);
        assert!(edit.delete_selection());
        assert_eq!(edit.text(), "two");
        assert!(edit.clear());
        assert!(!edit.clear());
        assert_eq!(edit.caret(), 0);
    }

    #[test]
    fn a_run_of_typing_is_undone_at_once() {
        let mut edit = edit("");
        for letter in ["a", "b", "c"] {
            edit.replace(None, letter);
        }
        edit.move_by(Motion::Start, false);
        edit.replace(None, "x");
        edit.replace(None, "y");
        assert_eq!(edit.text(), "xyabc");
        assert!(edit.undo());
        assert_eq!(edit.text(), "abc");
        assert_eq!(edit.caret(), 0);
        assert!(edit.undo());
        assert_eq!(edit.text(), "");
        assert!(!edit.undo());
        assert!(edit.redo());
        assert!(edit.redo());
        assert_eq!(edit.text(), "xyabc");
        assert_eq!(edit.caret(), 2);
        assert!(!edit.redo());
    }

    #[test]
    fn undo_brings_back_the_selection_that_was_replaced() {
        let mut edit = edit("one two");
        edit.select(4..7);
        edit.paste("2");
        edit.delete(Motion::Left);
        edit.delete(Motion::Left);
        assert_eq!(edit.text(), "one");
        edit.undo();
        assert_eq!(edit.text(), "one 2");
        edit.undo();
        assert_eq!(edit.text(), "one two");
        assert_eq!(edit.selection(), 4..7);
        // A new edit drops what could be redone.
        edit.replace(None, "3");
        assert!(!edit.redo());
    }

    #[test]
    fn set_text_forgets_the_history() {
        let mut edit = edit("");
        edit.replace(None, "a");
        edit.set_text("b");
        assert!(!edit.undo());
        assert_eq!(edit.text(), "b");
    }

    #[test]
    fn utf16_offsets() {
        // One unit, one unit for two bytes, two units for four bytes.
        let edit = edit("aü👍z");
        assert_eq!(edit.offset_to_utf16(0), 0);
        assert_eq!(edit.offset_to_utf16(3), 2);
        assert_eq!(edit.offset_to_utf16(7), 4);
        assert_eq!(edit.utf16_to_offset(2), 3);
        assert_eq!(edit.utf16_to_offset(4), 7);
        assert_eq!(edit.utf16_to_offset(99), 8);
        assert_eq!(edit.range_to_utf16(&(1..7)), 1..4);
        assert_eq!(edit.range_from_utf16(&(1..4)), 1..7);
    }

    #[test]
    fn text_from_the_input_system_replaces_the_selection() {
        let mut edit = edit("one two");
        edit.select(0..3);
        assert!(edit.replace(None, "1"));
        assert_eq!(edit.text(), "1 two");
        assert_eq!(edit.caret(), 1);
        // Or the range it names, wherever the caret is.
        assert!(edit.replace(Some(2..5), "2"));
        assert_eq!(edit.text(), "1 2");
        assert_eq!(edit.caret(), 3);
    }

    #[test]
    fn composing_with_a_dead_key() {
        let mut edit = at("gre", 2);
        // The accent on its own first, still being composed.
        assert!(edit.replace_and_mark(None, "¨", None));
        assert_eq!(edit.text(), "gr¨e");
        assert_eq!(edit.marked(), Some(2..4));
        // Then the letter it lands on replaces it.
        assert!(edit.replace(None, "ü"));
        assert_eq!(edit.text(), "grüe");
        assert_eq!(edit.marked(), None);
        assert_eq!(edit.caret(), 4);
        // All of that was one piece of typing.
        edit.undo();
        assert_eq!(edit.text(), "gre");
    }

    #[test]
    fn composing_with_an_input_method() {
        let mut edit = at("ab", 1);
        edit.replace_and_mark(None, "に", Some(1..1));
        edit.replace_and_mark(None, "にほ", Some(2..2));
        assert_eq!(edit.text(), "aにほb");
        assert_eq!(edit.marked(), Some(1..7));
        assert_eq!(edit.caret(), 7);
        // The input method selects part of what is being composed.
        edit.replace_and_mark(None, "日本", Some(0..1));
        assert_eq!(edit.selection(), 1..4);
        edit.replace(None, "日本");
        assert_eq!(edit.text(), "a日本b");
        assert_eq!(edit.marked(), None);
        // Giving up a composition leaves nothing marked.
        edit.replace_and_mark(None, "x", None);
        edit.replace_and_mark(None, "", None);
        assert_eq!(edit.text(), "a日本b");
        assert_eq!(edit.marked(), None);
    }
}
