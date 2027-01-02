//! A read-only table over tab-separated values: aligned columns under a header row
//! that stays in place while the rows below it scroll.
//!
//! [`TableData`] is the parsed model, [`TableView`] the widget that paints it, and
//! [`TableViewState`] the scroll position the two share between frames.

use std::ops::Range;

use karet_core::ThemeRole;
use karet_theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::style::Style;
use ratatui::widgets::StatefulWidget;
use unicode_segmentation::UnicodeSegmentation;

/// What separates two columns.
const SEPARATOR: &str = " │ ";
/// The cells [`SEPARATOR`] takes.
const SEPARATOR_WIDTH: usize = 3;

/// Tab-separated values, split into records with every column measured.
///
/// The first record is the header. Records are kept one per source line, blank lines
/// included, so the header is line 0 of a [`TextBuffer`](karet_text::TextBuffer)
/// holding the text, and data row `n` is its line `n + 1`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableData {
    text: String,
    /// Each record's bytes in `text`, without its line ending.
    records: Vec<Range<usize>>,
    /// The cells each column needs for its widest value.
    widths: Vec<usize>,
}

impl TableData {
    /// Read `text` as tab-separated values.
    ///
    /// Follows the `text/tab-separated-values` registration: a tab ends a field, a line
    /// ending ends a record, and nothing is quoted or escaped, so a quotation mark or a
    /// backslash is part of its value. Lines end wherever the editor ends them, which is
    /// not only at `\n` (see [`karet_text::lines`]). Records may differ in length: a
    /// short one leaves its last columns empty. Any text is valid.
    #[must_use]
    pub fn from_tsv(text: impl Into<String>) -> Self {
        let text = text.into();
        let mut records = Vec::new();
        let mut widths: Vec<usize> = Vec::new();
        for record in karet_text::lines(&text) {
            for (column, value) in record.split('\t').enumerate() {
                let width = display_width(value);
                match widths.get_mut(column) {
                    Some(widest) => *widest = width.max(*widest),
                    None => widths.push(width),
                }
            }
            // `record` is a slice of `text`: their addresses differ by its offset.
            let start = record.as_ptr().addr() - text.as_ptr().addr();
            records.push(start..start + record.len());
        }
        Self {
            text,
            records,
            widths,
        }
    }

    /// How many data rows there are, the header aside.
    #[must_use]
    pub fn row_count(&self) -> usize {
        self.records.len().saturating_sub(1)
    }

    /// How many columns the longest record has.
    #[must_use]
    pub fn column_count(&self) -> usize {
        self.widths.len()
    }

    /// The cells a whole row takes, separators included.
    #[must_use]
    pub fn width(&self) -> usize {
        let separators = self.widths.len().saturating_sub(1) * SEPARATOR_WIDTH;
        self.widths.iter().sum::<usize>() + separators
    }

    /// The header's values, left to right; empty when there is no text.
    pub fn header(&self) -> impl Iterator<Item = &str> {
        self.record(0)
    }

    /// The values of data row `row`, left to right; empty past the last row. A short
    /// record yields only the values it has.
    pub fn row(&self, row: usize) -> impl Iterator<Item = &str> {
        self.record(row.saturating_add(1))
    }

    fn record(&self, index: usize) -> impl Iterator<Item = &str> {
        self.records
            .get(index)
            .and_then(|record| self.text.get(record.clone()))
            .into_iter()
            .flat_map(|record| record.split('\t'))
    }
}

/// Where a [`TableView`] is scrolled to, and how much of the table it last showed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableViewState {
    row: usize,
    column: usize,
    visible_rows: usize,
}

impl TableViewState {
    /// The first data row shown below the header.
    #[must_use]
    pub const fn row(&self) -> usize {
        self.row
    }

    /// The leftmost terminal column of the table shown.
    #[must_use]
    pub const fn column(&self) -> usize {
        self.column
    }

    /// How many data rows the last frame had room for.
    #[must_use]
    pub const fn visible_rows(&self) -> usize {
        self.visible_rows
    }

    /// Show `row` first below the header. Like the editor, the table scrolls past its
    /// end: the next frame clamps `row` to [`TableData::row_count`], where only the
    /// header is left. To stop at a full page, stay [`visible_rows`](Self::visible_rows)
    /// short of that.
    pub const fn scroll_to_row(&mut self, row: usize) {
        self.row = row;
    }

    /// Show `column`, in terminal columns, leftmost. The next frame clamps it so that
    /// the table's right edge never leaves the right of the view.
    pub const fn scroll_to_column(&mut self, column: usize) {
        self.column = column;
    }
}

/// Paints a [`TableData`], its header pinned to the first row of the area.
#[derive(Clone, Copy, Debug)]
pub struct TableView<'a> {
    data: &'a TableData,
    theme: &'a Theme,
}

impl<'a> TableView<'a> {
    /// A view of `data` in the colors of `theme`.
    #[must_use]
    pub const fn new(data: &'a TableData, theme: &'a Theme) -> Self {
        Self { data, theme }
    }

    /// Paint record `index` across the one-row `area`, from table column `left`.
    fn paint_record(&self, index: usize, area: Rect, left: usize, style: Style, buf: &mut Buffer) {
        buf.set_style(area, style);
        let rule = style.patch(self.theme.style(ThemeRole::IndentGuide));
        let right = left + usize::from(area.width);
        let mut values = self.data.record(index);
        let mut start = 0;
        for (column, width) in self.data.widths.iter().enumerate() {
            if column > 0 {
                paint(SEPARATOR, start, area, left, rule, buf);
                start += SEPARATOR_WIDTH;
            }
            if start >= right {
                break;
            }
            let value = values.next().unwrap_or_default();
            if start + width > left {
                paint(value, start, area, left, style, buf);
            }
            start += width;
        }
    }
}

impl StatefulWidget for TableView<'_> {
    type State = TableViewState;

    fn render(self, area: Rect, buf: &mut Buffer, state: &mut Self::State) {
        let area = area.intersection(buf.area);
        state.visible_rows = usize::from(area.height.saturating_sub(1));
        state.row = state.row.min(self.data.row_count());
        state.column = state
            .column
            .min(self.data.width().saturating_sub(area.width.into()));
        if area.is_empty() || self.data.records.is_empty() {
            return;
        }
        let body = self.theme.style(ThemeRole::Foreground);
        let header = body
            .bg(self.theme.role(ThemeRole::CursorLine).to_ratatui())
            .add_modifier(Modifier::BOLD);
        let mut rows = area.rows();
        if let Some(row) = rows.next() {
            self.paint_record(0, row, state.column, header, buf);
        }
        for (row, index) in rows.zip(state.row + 1..self.data.records.len()) {
            self.paint_record(index, row, state.column, body, buf);
        }
    }
}

/// Paint `text`, which begins at table column `start`, into the one-row `area` whose
/// first cell is table column `left`. A wide glyph cut by either edge is left blank.
fn paint(text: &str, start: usize, area: Rect, left: usize, style: Style, buf: &mut Buffer) {
    let right = left + usize::from(area.width);
    let mut at = start;
    for (glyph, width) in glyphs(text) {
        if at + width > right {
            break;
        }
        if width > 0
            && let Some(offset) = at.checked_sub(left)
            && let Ok(offset) = u16::try_from(offset)
        {
            buf.set_stringn(area.x + offset, area.y, glyph, width, style);
        }
        at += width;
    }
}

/// The cells `text` takes as [`paint`] lays it out.
fn display_width(text: &str) -> usize {
    if text.bytes().all(|byte| (b' '..=b'~').contains(&byte)) {
        return text.len();
    }
    glyphs(text).map(|(_, width)| width).sum()
}

/// The grapheme clusters of `text` and the cells each takes; a control character takes
/// none, and is not painted.
fn glyphs(text: &str) -> impl Iterator<Item = (&str, usize)> {
    text.graphemes(true).map(|cluster| {
        let mut chars = cluster.chars();
        let width = match (chars.next(), chars.next()) {
            (Some(ch), None) => unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0),
            _ => unicode_width::UnicodeWidthStr::width(cluster),
        };
        (cluster, width)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(data: &TableData, state: &mut TableViewState, width: u16, height: u16) -> Buffer {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        TableView::new(data, &Theme::dark()).render(area, &mut buf, state);
        buf
    }

    /// The painted rows, trailing blanks trimmed.
    fn lines(buf: &Buffer) -> Vec<String> {
        buf.area
            .rows()
            .map(|row| {
                let text: String = row.positions().map(|at| buf[at].symbol()).collect();
                text.trim_end().to_owned()
            })
            .collect()
    }

    fn numbered(rows: usize) -> TableData {
        let rows: String = (1..=rows).map(|n| format!("r{n}\tv{n}\n")).collect();
        TableData::from_tsv(format!("id\tvalue\n{rows}"))
    }

    #[test]
    fn the_first_record_is_the_header_and_the_rest_are_rows() {
        let data = TableData::from_tsv("name\tqty\nbolt\t12\r\nnut\t7");
        assert_eq!(data.header().collect::<Vec<_>>(), ["name", "qty"]);
        assert_eq!((data.row_count(), data.column_count()), (2, 2));
        assert_eq!(data.row(0).collect::<Vec<_>>(), ["bolt", "12"]);
        assert_eq!(data.row(1).collect::<Vec<_>>(), ["nut", "7"]);
        assert_eq!(data.row(2).count(), 0);
        assert_eq!(data.row(usize::MAX).count(), 0);
        assert_eq!(data.width(), 4 + 3 + 3);
    }

    #[test]
    fn a_final_line_ending_adds_no_row_but_a_blank_line_is_one() {
        assert_eq!(TableData::from_tsv("a\n1\n").row_count(), 1);
        let data = TableData::from_tsv("a\tb\n\n1\t2\n");
        assert_eq!(data.row_count(), 2);
        assert_eq!(data.row(0).collect::<Vec<_>>(), [""]);
        assert_eq!(data.row(1).collect::<Vec<_>>(), ["1", "2"]);
    }

    #[test]
    fn records_break_where_the_text_buffer_breaks_lines() {
        let text = "h\r1\u{b}2\u{c}3\u{85}4\u{2028}é\t日\u{2029}6\r\n\r7\n";
        let data = TableData::from_tsv(text);
        let buffer = karet_text::TextBuffer::from_text(text);
        // The buffer also counts the empty line after the final break.
        assert_eq!(data.records.len() + 1, buffer.line_count());
        for index in 0..data.records.len() {
            let record = data.record(index).collect::<Vec<_>>().join("\t");
            assert_eq!(Some(record), buffer.line(index), "line {index}");
        }
    }

    #[test]
    fn quotes_and_backslashes_are_ordinary_text() {
        let data = TableData::from_tsv("a\tb\n\"x\ty\"\\n\n");
        assert_eq!(data.row(0).collect::<Vec<_>>(), ["\"x", "y\"\\n"]);
    }

    #[test]
    fn empty_fields_keep_their_columns_and_the_longest_record_sets_the_count() {
        let data = TableData::from_tsv("a\n\t\tz\n");
        assert_eq!(data.column_count(), 3);
        assert_eq!(data.row(0).collect::<Vec<_>>(), ["", "", "z"]);
        let buf = render(&data, &mut TableViewState::default(), 12, 2);
        assert_eq!(lines(&buf), ["a │  │", "  │  │ z"]);
    }

    #[test]
    fn empty_text_is_an_empty_table_that_paints_nothing() {
        let data = TableData::from_tsv("");
        assert_eq!((data.row_count(), data.column_count()), (0, 0));
        assert_eq!((data.width(), data.header().count()), (0, 0));
        let buf = render(&data, &mut TableViewState::default(), 6, 2);
        assert_eq!(buf, Buffer::empty(buf.area));
    }

    #[test]
    fn columns_line_up_under_a_bold_header() {
        let theme = Theme::dark();
        let data = TableData::from_tsv("id\tname\n1\tbolt\n200\tx\n");
        let buf = render(&data, &mut TableViewState::default(), 14, 4);
        assert_eq!(lines(&buf), ["id  │ name", "1   │ bolt", "200 │ x", ""]);
        let header = theme.role(ThemeRole::CursorLine).to_ratatui();
        for x in 0..14 {
            assert_eq!(buf[(x, 0)].bg, header, "the header spans the view at {x}");
            assert_ne!(buf[(x, 1)].bg, header);
        }
        assert!(buf[(0, 0)].modifier.contains(Modifier::BOLD));
        assert!(!buf[(0, 1)].modifier.contains(Modifier::BOLD));
        assert_eq!(
            buf[(4, 1)].fg,
            theme.role(ThemeRole::IndentGuide).to_ratatui()
        );
    }

    #[test]
    fn wide_glyphs_clusters_and_control_characters_do_not_break_alignment() {
        let data = TableData::from_tsv("h\tn\n日本\t1\ne\u{301}\t2\na\u{7}b\t3\n");
        assert_eq!(data.width(), 4 + 3 + 1);
        let buf = render(&data, &mut TableViewState::default(), 8, 4);
        for (y, value) in [(0, "n"), (1, "1"), (2, "2"), (3, "3")] {
            assert_eq!((buf[(5, y)].symbol(), buf[(7, y)].symbol()), ("│", value));
        }
        assert_eq!(buf[(0, 2)].symbol(), "e\u{301}");
        assert_eq!((buf[(0, 3)].symbol(), buf[(1, 3)].symbol()), ("a", "b"));
    }

    #[test]
    fn rows_scroll_under_the_pinned_header_until_only_it_is_left() {
        let data = numbered(10);
        let mut state = TableViewState::default();
        state.scroll_to_row(4);
        let buf = render(&data, &mut state, 12, 4);
        assert_eq!(
            lines(&buf),
            ["id  │ value", "r5  │ v5", "r6  │ v6", "r7  │ v7"]
        );
        assert_eq!((state.row(), state.visible_rows()), (4, 3));

        state.scroll_to_row(9);
        let buf = render(&data, &mut state, 12, 4);
        assert_eq!(lines(&buf), ["id  │ value", "r10 │ v10", "", ""]);
        state.scroll_to_row(usize::MAX);
        let buf = render(&data, &mut state, 12, 4);
        assert_eq!(state.row(), 10);
        assert_eq!(lines(&buf), ["id  │ value", "", "", ""]);
    }

    #[test]
    fn columns_scroll_with_the_header_and_stop_at_the_right_edge() {
        let data = TableData::from_tsv("left\tmiddle\tright\n1\t2\t3\n");
        let mut state = TableViewState::default();
        state.scroll_to_column(7);
        let buf = render(&data, &mut state, 9, 2);
        assert_eq!(lines(&buf), ["middle │", "2      │"]);

        state.scroll_to_column(usize::MAX);
        let buf = render(&data, &mut state, 9, 2);
        assert_eq!(state.column(), data.width() - 9);
        assert_eq!(lines(&buf), ["e │ right", "  │ 3"]);
    }

    #[test]
    fn a_wide_glyph_cut_by_an_edge_is_left_blank() {
        let data = TableData::from_tsv("日本\n");
        let mut state = TableViewState::default();
        let buf = render(&data, &mut state, 3, 1);
        assert_eq!((buf[(0, 0)].symbol(), buf[(2, 0)].symbol()), ("日", " "));
        state.scroll_to_column(1);
        let buf = render(&data, &mut state, 3, 1);
        assert_eq!((buf[(0, 0)].symbol(), buf[(1, 0)].symbol()), (" ", "本"));
    }

    #[test]
    fn an_area_with_no_room_for_rows_still_keeps_a_valid_position() {
        let data = numbered(3);
        let mut state = TableViewState::default();
        state.scroll_to_row(9);
        let _ = render(&data, &mut state, 0, 0);
        assert_eq!((state.row(), state.visible_rows()), (3, 0));
        let buf = render(&data, &mut state, 10, 1);
        assert_eq!(lines(&buf), ["id │ value"]);
    }
}
