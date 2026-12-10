//! Cached word-wrap row positions, so redraws don't rescan the whole file.

use ropey::Rope;

/// `starts[l]` is the first visual row of line `l`. Entries are filled lazily and stay valid for
/// every line up to the earliest edit.
#[derive(Debug, Clone, Default)]
pub struct WrapIndex {
    cols: usize,
    starts: Vec<usize>,
}

impl WrapIndex {
    /// Forget everything that depends on the text of `line` or any line after it.
    pub fn invalidate_from(&mut self, line: usize) {
        self.starts.truncate(line.saturating_add(1));
    }

    /// Bring the index up to date for `rope` wrapped at `cols` columns.
    fn update(&mut self, rope: &Rope, cols: usize) {
        if self.cols != cols {
            self.cols = cols;
            self.starts.clear();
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
        for line in rope.lines_at(done) {
            let mut len = line.len_chars();
            if len > 0 && line.char(len - 1) == '\n' {
                len -= 1;
            }
            row += len.div_ceil(cols).max(1);
            self.starts.push(row);
        }
    }

    pub fn total_rows(&mut self, rope: &Rope, cols: usize) -> usize {
        self.update(rope, cols.max(1));
        self.starts[self.starts.len() - 1]
    }

    /// First visual row of `line` (clamped to the end of the text).
    pub fn first_row_of_line(&mut self, rope: &Rope, cols: usize, line: usize) -> usize {
        self.update(rope, cols.max(1));
        self.starts[line.min(self.starts.len() - 1)]
    }

    /// `(line, wrapped segment within that line)` shown at visual row `row`, clamped to the last row.
    pub fn line_at_row(&mut self, rope: &Rope, cols: usize, row: usize) -> (usize, usize) {
        let row = row.min(self.total_rows(rope, cols) - 1);
        let line = self.starts.partition_point(|&s| s <= row) - 1;
        (line, row - self.starts[line])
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
        assert_eq!(idx.total_rows(&rope, 4), 6);
        assert_eq!(idx.first_row_of_line(&rope, 4, 2), 4);
        assert_eq!(idx.line_at_row(&rope, 4, 0), (0, 0));
        assert_eq!(idx.line_at_row(&rope, 4, 2), (0, 2));
        assert_eq!(idx.line_at_row(&rope, 4, 3), (1, 0));
        assert_eq!(idx.line_at_row(&rope, 4, 99), (3, 0));
        // A new width rebuilds
        assert_eq!(idx.total_rows(&rope, 100), 4);
        assert_eq!(idx.total_rows(&Rope::new(), 4), 1);
    }
}
