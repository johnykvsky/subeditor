//! Screen columns ("cells") of text in a monospace grid: tabs, and characters two cells wide.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// One user-perceived character and the cells it covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell<'a> {
    pub text: &'a str,
    /// Position in the text, in chars.
    pub char_start: usize,
    pub char_len: usize,
    /// First screen column.
    pub vcol: usize,
    pub width: usize,
}

/// Iterates over the cells of a single line.
pub struct Cells<'a> {
    rest: &'a str,
    char_pos: usize,
    tab_size: usize,
    vcol: usize,
}

impl<'a> Cells<'a> {
    /// `vcol` is the screen column `text` starts at, which tab stops depend on.
    pub fn new(text: &'a str, vcol: usize, tab_size: usize) -> Self {
        Self {
            rest: text,
            char_pos: 0,
            tab_size: tab_size.max(1),
            vcol,
        }
    }
}

impl<'a> Iterator for Cells<'a> {
    type Item = Cell<'a>;

    fn next(&mut self) -> Option<Cell<'a>> {
        let bytes = self.rest.as_bytes();
        let first = *bytes.first()?;
        // ASCII can only join a cluster with a non-ASCII character after it
        let (len, char_len, width) = if first.is_ascii() && bytes.get(1).is_none_or(u8::is_ascii) {
            let width = if first == b'\t' {
                self.tab_size - self.vcol % self.tab_size
            } else {
                1
            };
            (1, 1, width)
        } else {
            let g = self.rest.graphemes(true).next()?;
            let width = if g == "\t" {
                self.tab_size - self.vcol % self.tab_size
            } else {
                g.width().clamp(1, 2)
            };
            (g.len(), g.chars().count(), width)
        };
        let (text, rest) = self.rest.split_at(len);
        let cell = Cell {
            text,
            char_start: self.char_pos,
            char_len,
            vcol: self.vcol,
            width,
        };
        self.rest = rest;
        self.char_pos += char_len;
        self.vcol += width;
        Some(cell)
    }
}

/// Screen column right after `text`, which starts at column `vcol`.
pub fn end_vcol(text: &str, vcol: usize, tab_size: usize) -> usize {
    Cells::new(text, vcol, tab_size)
        .last()
        .map_or(vcol, |c| c.vcol + c.width)
}

/// Char column in `line` closest to screen column `target_vcol`.
pub fn visual_col_to_char_col(line: &str, target_vcol: usize, tab_size: usize) -> usize {
    let mut end = 0;
    for c in Cells::new(line, 0, tab_size) {
        if c.vcol + c.width / 2 >= target_vcol {
            return c.char_start;
        }
        end = c.char_start + c.char_len;
    }
    end
}

/// Char positions at which the rows of `text` start when wrapped at `cols` columns (the first is
/// 0). Every row starts at screen column 0; a character that doesn't fit moves to the next row.
pub fn wrap_starts(text: &str, cols: usize, tab_size: usize) -> Vec<usize> {
    let mut starts = vec![0];
    let mut cells = Cells::new(text, 0, tab_size);
    while let Some(c) = cells.next() {
        if c.vcol > 0 && c.vcol + c.width > cols {
            starts.push(c.char_start);
            cells.vcol = end_vcol(c.text, 0, tab_size);
        }
    }
    starts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_tabs_wide_and_combined_characters() {
        assert_eq!(end_vcol("abc", 0, 4), 3);
        assert_eq!(end_vcol("a\tb", 0, 4), 5);
        assert_eq!(end_vcol("\t", 3, 4), 4);
        assert_eq!(end_vcol("za\u{17c}\u{f3}\u{142}\u{107}", 0, 4), 6);
        assert_eq!(end_vcol("\u{6f22}\u{5b57}", 0, 4), 4);
        assert_eq!(end_vcol("e\u{301}x", 0, 4), 2);
        // A family emoji joined from five code points
        assert_eq!(
            end_vcol("\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}", 0, 4),
            2
        );
    }

    #[test]
    fn wraps_by_screen_columns() {
        assert_eq!(wrap_starts("abcdefgh", 4, 4), [0, 4]);
        assert_eq!(wrap_starts("\tab\tc", 6, 4), [0, 3]);
        // The second wide character would straddle the edge
        assert_eq!(wrap_starts("ab\u{6f22}\u{5b57}", 5, 4), [0, 3]);
        // A tab wider than the row still makes progress
        assert_eq!(wrap_starts("\t\tx", 3, 8), [0, 1, 2]);
    }
}
