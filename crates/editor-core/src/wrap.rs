//! Cached word-wrap row positions, so redraws don't rescan the whole file.

use std::collections::BTreeMap;

use ropey::{Rope, RopeSlice};

use crate::cells::wrap_starts;

/// `starts[l]` is the first visual row of line `l`. Entries are filled lazily and stay valid for
/// every line up to the earliest edit.
#[derive(Debug, Clone, Default)]
pub struct WrapIndex {
    cols: usize,
    tab_size: usize,
    starts: Vec<usize>,
    /// Row starts (char columns) of wrapped lines where a char isn't always one column wide.
    uneven: BTreeMap<usize, Vec<usize>>,
}

/// Every char takes exactly one column.
pub fn is_even(line: RopeSlice) -> bool {
    line.chunks()
        .all(|c| c.is_ascii() && !c.as_bytes().contains(&b'\t'))
}

impl WrapIndex {
    /// Forget everything that depends on the text of `line` or any line after it.
    pub fn invalidate_from(&mut self, line: usize) {
        self.starts.truncate(line.saturating_add(1));
        self.uneven.split_off(&line);
    }

    /// Bring the index up to date for `rope` wrapped at `cols` columns.
    pub fn update(&mut self, rope: &Rope, cols: usize, tab_size: usize) {
        let cols = cols.max(1);
        if (self.cols, self.tab_size) != (cols, tab_size) {
            self.cols = cols;
            self.tab_size = tab_size;
            self.starts.clear();
            self.uneven.clear();
        }
        if self.starts.is_empty() {
            self.starts.push(0);
        }
        let lines = rope.len_lines();
        let done = self.starts.len() - 1;
        if done >= lines {
            return;
        }
        self.starts.reserve(lines - done);
        let mut row = self.starts[done];
        for (i, line) in rope.lines_at(done).enumerate() {
            let mut len = line.len_chars();
            if len > 0 && line.char(len - 1) == '\n' {
                len -= 1;
            }
            row += if is_even(line) {
                len.div_ceil(cols).max(1)
            } else {
                let starts = wrap_starts(&line.slice(..len).to_string(), cols, tab_size);
                let rows = starts.len();
                if rows > 1 {
                    self.uneven.insert(done + i, starts);
                }
                rows
            };
            self.starts.push(row);
        }
    }

    /// Columns the text was last wrapped at; 0 before the first `update`.
    pub fn cols(&self) -> usize {
        self.cols
    }

    // The methods below need an `update` after the last change to the text.

    pub fn total_rows(&self) -> usize {
        self.starts.last().copied().unwrap_or(0)
    }

    /// Visual row showing char column `col` of `line`. A column where a row ends and the next one
    /// starts belongs to the end of the earlier row, where the caret is drawn.
    pub fn row_of(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.starts.len().saturating_sub(2));
        let segment = match self.uneven.get(&line) {
            Some(starts) => starts.partition_point(|&s| s < col).saturating_sub(1),
            // An uneven line without an entry has a single row, however many chars it has
            None if self.starts[line + 1] - self.starts[line] == 1 => 0,
            None => col.saturating_sub(1) / self.cols,
        };
        self.starts[line] + segment
    }

    /// `(line, wrapped segment within that line)` shown at visual row `row`, clamped to the last row.
    pub fn line_at_row(&self, row: usize) -> (usize, usize) {
        let row = row.min(self.total_rows().saturating_sub(1));
        let line = self.starts.partition_point(|&s| s <= row) - 1;
        (line, row - self.starts[line])
    }

    /// Char columns `(start, end)` of a wrapped segment of `line`, which is `len` chars long.
    pub fn segment_cols(&self, line: usize, segment: usize, len: usize) -> (usize, usize) {
        match self.uneven.get(&line) {
            Some(starts) => (
                starts.get(segment).copied().unwrap_or(len),
                starts.get(segment + 1).copied().unwrap_or(len),
            ),
            // An uneven line without an entry has a single row
            None if self.starts[line + 1] - self.starts[line] == 1 => (0, len),
            None => (
                (segment * self.cols).min(len),
                ((segment + 1) * self.cols).min(len),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_rows_to_lines_and_back() {
        // Rows at 4 columns: "abcdefghij" -> 3, "" -> 1, "abcd" -> 1, trailing empty line -> 1
        let rope = Rope::from_str("abcdefghij\n\nabcd\n");
        let mut idx = WrapIndex::default();
        idx.update(&rope, 4, 4);
        assert_eq!(idx.total_rows(), 6);
        assert_eq!(idx.row_of(2, 0), 4);
        assert_eq!(idx.row_of(0, 4), 0); // the end of the first row
        assert_eq!(idx.row_of(0, 5), 1);
        assert_eq!(idx.line_at_row(0), (0, 0));
        assert_eq!(idx.line_at_row(2), (0, 2));
        assert_eq!(idx.line_at_row(3), (1, 0));
        assert_eq!(idx.line_at_row(99), (3, 0));
        // More chars than columns, but combining accents take none: a single row
        let accents = Rope::from_str(&"e\u{301}".repeat(4));
        let mut one = WrapIndex::default();
        one.update(&accents, 4, 4);
        assert_eq!((one.total_rows(), one.row_of(0, 8)), (1, 0));
        // A new width rebuilds
        idx.update(&rope, 100, 4);
        assert_eq!(idx.total_rows(), 4);
        idx.update(&Rope::new(), 4, 4);
        assert_eq!(idx.total_rows(), 1);
    }
}
