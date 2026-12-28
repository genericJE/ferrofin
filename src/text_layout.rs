//! Text laid out for a field: where each character of it is on screen. With a
//! width to wrap at it may take several lines, otherwise it is a single one.
//!
//! Offsets are bytes into the text, and places are measured from its top left.

use gpui::{
    App, Pixels, Point, ShapedLine, SharedString, TextAlign, TextRun, Window, WrappedLine, point,
    px,
};
use std::ops::Range;
use std::rc::Rc;

#[derive(Clone)]
enum Lines {
    One(Box<ShapedLine>),
    /// What stands between line breaks, each wrapped, with the offset and
    /// the height it starts at.
    Many(Rc<Vec<(usize, Pixels, WrappedLine)>>),
}

#[derive(Clone)]
pub struct TextLayout {
    lines: Lines,
    line_height: Pixels,
}

impl TextLayout {
    pub fn new(
        text: SharedString,
        font_size: Pixels,
        runs: &[TextRun],
        wrap: Option<Pixels>,
        window: &Window,
    ) -> Self {
        let line_height = window.line_height();
        let system = window.text_system();
        let wrapped = wrap.map(|width| {
            system.shape_text(text.clone(), font_size, runs, Some(width.max(px(1.))), None)
        });
        let lines = match wrapped {
            Some(Ok(wrapped)) => {
                let (mut offset, mut top) = (0, px(0.));
                let place = |line: WrappedLine| {
                    let placed = (offset, top, line);
                    // One more for the line break.
                    offset += placed.2.len() + 1;
                    top += placed.2.size(line_height).height;
                    placed
                };
                Lines::Many(Rc::new(wrapped.into_iter().map(place).collect()))
            }
            _ => Lines::One(Box::new(system.shape_line(text, font_size, runs, None))),
        };
        Self { lines, line_height }
    }

    pub fn line_height(&self) -> Pixels {
        self.line_height
    }

    /// The height of the letters with their ascenders and descenders.
    pub fn letter_height(&self) -> Pixels {
        let height = match &self.lines {
            Lines::One(line) => line.ascent + line.descent,
            Lines::Many(lines) => lines.first().map_or(self.line_height, |(_, _, line)| {
                line.ascent() + line.descent()
            }),
        };
        height.min(self.line_height)
    }

    pub fn width(&self) -> Pixels {
        match &self.lines {
            Lines::One(line) => line.width(),
            // They are wrapped to fit.
            Lines::Many(_) => px(0.),
        }
    }

    pub fn height(&self) -> Pixels {
        match &self.lines {
            Lines::One(_) => self.line_height,
            Lines::Many(lines) => lines.last().map_or(self.line_height, |(_, top, line)| {
                *top + line.size(self.line_height).height
            }),
        }
    }

    /// The top left corner of the character at `offset`.
    pub fn place(&self, offset: usize) -> Point<Pixels> {
        match &self.lines {
            Lines::One(line) => point(line.x_for_index(offset), px(0.)),
            Lines::Many(lines) => {
                let line = lines.iter().rev().find(|(start, ..)| *start <= offset);
                let Some((start, top, line)) = line else {
                    return Point::default();
                };
                let offset = (offset - start).min(line.len());
                let rows = rows(line);
                // Between two rows it is at the front of the second.
                let row = rows.iter().rposition(|row| row.start <= offset);
                let row = row.unwrap_or(0);
                let x = x_of(line, offset) - x_of(line, rows[row].start);
                point(x, *top + self.line_height * row as f32)
            }
        }
    }

    /// The offset nearest to `place`.
    pub fn offset_near(&self, place: Point<Pixels>) -> usize {
        match &self.lines {
            Lines::One(line) => line.closest_index_for_x(place.x),
            Lines::Many(lines) => {
                let y = place.y.max(px(0.));
                let line = lines.iter().rev().find(|(_, top, _)| *top <= y);
                let Some((start, top, line)) = line else {
                    return 0;
                };
                let rows = rows(line);
                // Below the last row counts as on it.
                let index = ((y - *top) / self.line_height) as usize;
                let index = index.min(rows.len() - 1);
                let row = &rows[index];
                let x = x_of(line, row.start) + place.x.max(px(0.));
                let mut offset = line.unwrapped_layout.closest_index_for_x(x);
                if index + 1 < rows.len() && offset >= row.end {
                    // Behind its last character is the front of the next row,
                    // so this stays before it.
                    offset = last_character(line, row.end);
                }
                let offset = offset.max(row.start);
                start + offset
            }
        }
    }

    /// What `range` covers, line by line: where it starts and how wide it is.
    pub fn spans(&self, range: Range<usize>) -> Vec<(Point<Pixels>, Pixels)> {
        let Lines::Many(lines) = &self.lines else {
            let (start, end) = (self.place(range.start), self.place(range.end));
            return vec![(start, end.x - start.x)];
        };
        let mut spans = Vec::new();
        for (start, top, line) in lines.iter() {
            for (index, row) in rows(line).into_iter().enumerate() {
                let (first, last) = (start + row.start, start + row.end);
                let covered = range.start.max(first)..range.end.min(last);
                // A break that is selected shows as a sliver, so that empty
                // lines do too.
                let breaks = last == start + line.len() && range.contains(&last);
                if covered.start < covered.end || (breaks && covered.start <= last) {
                    let row_x = x_of(line, row.start);
                    let x = |offset: usize| x_of(line, offset - start) - row_x;
                    let left = x(covered.start);
                    let sliver = if breaks { px(4.) } else { px(0.) };
                    let width = x(covered.end.max(covered.start)) - left + sliver;
                    let y = *top + self.line_height * index as f32;
                    spans.push((point(left, y), width));
                }
            }
        }
        spans
    }

    pub fn paint(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        let (height, left) = (self.line_height, TextAlign::Left);
        // A line that cannot be drawn is left out.
        match &self.lines {
            Lines::One(line) => {
                let _ = line.paint(origin, height, left, None, window, cx);
            }
            Lines::Many(lines) => {
                for (_, top, line) in lines.iter() {
                    let place = origin + point(px(0.), *top);
                    let _ = line.paint(place, height, left, None, window, cx);
                }
            }
        }
    }
}

/// What of a line is on each of the rows that wrapping makes of it.
fn rows(line: &WrappedLine) -> Vec<Range<usize>> {
    let mut start = 0;
    let breaks = line.wrap_boundaries().iter();
    let breaks = breaks.map(|at| line.runs()[at.run_ix].glyphs[at.glyph_ix].index);
    let mut row = |end| std::mem::replace(&mut start, end)..end;
    let mut rows: Vec<_> = breaks.map(&mut row).collect();
    rows.push(row(line.len()));
    rows
}

fn x_of(line: &WrappedLine, offset: usize) -> Pixels {
    line.unwrapped_layout.x_for_index(offset)
}

/// Where the last character before `end` starts.
fn last_character(line: &WrappedLine, end: usize) -> usize {
    let glyphs = line.runs().iter().flat_map(|run| run.glyphs.iter());
    let starts = glyphs.map(|glyph| glyph.index);
    starts.filter(|start| *start < end).max().unwrap_or(0)
}
