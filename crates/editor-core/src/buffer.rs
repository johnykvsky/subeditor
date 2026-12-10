use ropey::Rope;
use unicode_segmentation::UnicodeSegmentation;

/// Core text buffer backed by `ropey::Rope`.
/// Internally stores Unix `\n` line endings for consistent indexing and regex behavior;
/// original/target `LineEnding` is tracked at the `Document` level and applied on save.
#[derive(Debug, Clone)]
pub struct TextBuffer {
    rope: Rope,
}

impl Default for TextBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl TextBuffer {
    pub fn new() -> Self {
        Self { rope: Rope::new() }
    }

    // Infallible, unlike `std::str::FromStr`
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> Self {
        Self {
            rope: Rope::from_str(text),
        }
    }

    pub fn from_rope(rope: Rope) -> Self {
        Self { rope }
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    pub fn len_lines(&self) -> usize {
        self.rope.len_lines().max(1)
    }

    pub fn is_empty(&self) -> bool {
        self.rope.len_chars() == 0
    }

    pub fn insert(&mut self, char_idx: usize, text: &str) {
        let idx = char_idx.min(self.len_chars());
        self.rope.insert(idx, text);
    }

    pub fn remove(&mut self, start: usize, end: usize) -> String {
        let len = self.len_chars();
        let s = start.min(len);
        let e = end.min(len);
        if s >= e {
            return String::new();
        }
        let removed = self.rope.slice(s..e).to_string();
        self.rope.remove(s..e);
        removed
    }

    pub fn slice_to_string(&self, start: usize, end: usize) -> String {
        let len = self.len_chars();
        let s = start.min(len);
        let e = end.min(len);
        if s >= e {
            return String::new();
        }
        self.rope.slice(s..e).to_string()
    }

    pub fn to_string_full(&self) -> String {
        self.rope.to_string()
    }

    pub fn char_at(&self, char_idx: usize) -> Option<char> {
        if char_idx < self.len_chars() {
            Some(self.rope.char(char_idx))
        } else {
            None
        }
    }

    /// Returns the line text without its trailing `\n`.
    pub fn line_text_no_eol(&self, line_idx: usize) -> String {
        if line_idx >= self.rope.len_lines() {
            return String::new();
        }
        let s = self.rope.line(line_idx).to_string();
        s.strip_suffix('\n').unwrap_or(&s).to_string()
    }

    /// Returns a slice of a line capped for safe display/shaping on ultra-long lines.
    pub fn line_slice_chars(&self, line_idx: usize, start_col: usize, max_chars: usize) -> String {
        if line_idx >= self.rope.len_lines() {
            return String::new();
        }
        let line_start = self.rope.line_to_char(line_idx);
        let line_len = self.line_len_chars_no_eol(line_idx);
        if start_col >= line_len {
            return String::new();
        }
        let end_col = (start_col + max_chars).min(line_len);
        self.rope
            .slice(line_start + start_col..line_start + end_col)
            .to_string()
    }

    pub fn line_start_char(&self, line_idx: usize) -> usize {
        let line_idx = line_idx.min(self.rope.len_lines().saturating_sub(1));
        self.rope.line_to_char(line_idx)
    }

    pub fn line_len_chars_no_eol(&self, line_idx: usize) -> usize {
        if line_idx >= self.rope.len_lines() {
            return 0;
        }
        let line = self.rope.line(line_idx);
        let len = line.len_chars();
        if len > 0 && line.char(len - 1) == '\n' {
            len - 1
        } else {
            len
        }
    }

    pub fn line_end_char_no_eol(&self, line_idx: usize) -> usize {
        self.line_start_char(line_idx) + self.line_len_chars_no_eol(line_idx)
    }

    pub fn line_end_char_with_eol(&self, line_idx: usize) -> usize {
        if line_idx >= self.rope.len_lines() {
            return self.len_chars();
        }
        let line = self.rope.line(line_idx);
        self.line_start_char(line_idx) + line.len_chars()
    }

    pub fn char_to_line_col(&self, char_idx: usize) -> (usize, usize) {
        let idx = char_idx.min(self.len_chars());
        let line = self.rope.char_to_line(idx);
        let col = idx - self.rope.line_to_char(line);
        (line, col)
    }

    pub fn line_col_to_char(&self, line_idx: usize, col: usize) -> usize {
        let max_line = self.rope.len_lines().saturating_sub(1);
        let line = line_idx.min(max_line);
        let line_len = self.line_len_chars_no_eol(line);
        self.line_start_char(line) + col.min(line_len)
    }

    pub fn byte_to_char(&self, byte_idx: usize) -> usize {
        self.rope.byte_to_char(byte_idx.min(self.len_bytes()))
    }

    pub fn char_to_byte(&self, char_idx: usize) -> usize {
        self.rope.char_to_byte(char_idx.min(self.len_chars()))
    }

    /// Grapheme-aware previous cursor position.
    pub fn prev_grapheme_boundary(&self, char_idx: usize) -> usize {
        let idx = char_idx.min(self.len_chars());
        if idx == 0 {
            return 0;
        }
        // Inspect a small window before `idx` (up to 64 chars) for grapheme clusters.
        let win_start = idx.saturating_sub(64);
        let window = self.slice_to_string(win_start, idx);
        if let Some(last_g) = window.graphemes(true).next_back() {
            idx - last_g.chars().count()
        } else {
            idx - 1
        }
    }

    /// Grapheme-aware next cursor position.
    pub fn next_grapheme_boundary(&self, char_idx: usize) -> usize {
        let len = self.len_chars();
        let idx = char_idx.min(len);
        if idx >= len {
            return len;
        }
        let win_end = (idx + 64).min(len);
        let window = self.slice_to_string(idx, win_end);
        if let Some(first_g) = window.graphemes(true).next() {
            idx + first_g.chars().count()
        } else {
            idx + 1
        }
    }

    pub fn is_word_char(c: char) -> bool {
        c.is_alphanumeric() || c == '_'
    }

    pub fn prev_word_boundary(&self, char_idx: usize) -> usize {
        let mut idx = char_idx.min(self.len_chars());
        if idx == 0 {
            return 0;
        }
        // Step back one
        idx -= 1;
        // Skip whitespace on same line or newline
        while idx > 0 {
            let c = self.rope.char(idx);
            if !c.is_whitespace() {
                break;
            }
            if c == '\n' && idx + 1 < char_idx {
                return idx + 1;
            }
            idx -= 1;
        }
        let target_is_word = Self::is_word_char(self.rope.char(idx));
        while idx > 0 {
            let prev = self.rope.char(idx - 1);
            if prev.is_whitespace() || Self::is_word_char(prev) != target_is_word {
                break;
            }
            idx -= 1;
        }
        idx
    }

    pub fn next_word_boundary(&self, char_idx: usize) -> usize {
        let len = self.len_chars();
        let mut idx = char_idx.min(len);
        if idx >= len {
            return len;
        }
        let first = self.rope.char(idx);
        if first == '\n' {
            return idx + 1;
        }
        if first.is_whitespace() {
            while idx < len {
                let c = self.rope.char(idx);
                if !c.is_whitespace() || c == '\n' {
                    break;
                }
                idx += 1;
            }
            return idx;
        }
        let target_is_word = Self::is_word_char(first);
        while idx < len {
            let c = self.rope.char(idx);
            if c.is_whitespace() || Self::is_word_char(c) != target_is_word {
                break;
            }
            idx += 1;
        }
        idx
    }

    /// Returns the word span `(start_char, end_char)` under or immediately adjacent to `char_idx`.
    pub fn word_range_at(&self, char_idx: usize) -> Option<(usize, usize)> {
        let len = self.len_chars();
        if len == 0 {
            return None;
        }
        let probe = if char_idx < len && Self::is_word_char(self.rope.char(char_idx)) {
            char_idx
        } else if char_idx > 0 && Self::is_word_char(self.rope.char(char_idx - 1)) {
            char_idx - 1
        } else {
            return None;
        };

        let mut start = probe;
        while start > 0 && Self::is_word_char(self.rope.char(start - 1)) {
            start -= 1;
        }
        let mut end = probe + 1;
        while end < len && Self::is_word_char(self.rope.char(end)) {
            end += 1;
        }
        Some((start, end))
    }

    /// Leading whitespace string of `line_idx`.
    pub fn line_indent_str(&self, line_idx: usize) -> String {
        let text = self.line_text_no_eol(line_idx);
        text.chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect()
    }

    /// Sublime-style indentation auto-detection.
    /// Samples up to 500 lines and returns `Some((insert_spaces, tab_size))`.
    pub fn detect_indentation(&self) -> Option<(bool, usize)> {
        let max_lines = self.len_lines().min(500);
        let mut tab_lines = 0usize;
        let mut space_lines = 0usize;
        let mut diff_counts = [0usize; 9]; // index 2..=8
        let mut prev_spaces = 0usize;

        for line_idx in 0..max_lines {
            let line = self.rope.line(line_idx);
            let mut chars = line.chars();
            let Some(first) = chars.next() else {
                continue;
            };
            if first == '\n' {
                continue;
            }
            if first == '\t' {
                tab_lines += 1;
                prev_spaces = 0;
            } else if first == ' ' {
                let mut count = 1usize;
                let mut only_spaces = true;
                for c in chars {
                    if c == ' ' {
                        count += 1;
                    } else if c == '\n' {
                        only_spaces = true;
                        break;
                    } else {
                        only_spaces = false;
                        break;
                    }
                }
                if only_spaces {
                    continue;
                }
                space_lines += 1;
                let diff = count.abs_diff(prev_spaces);
                if (2..=8).contains(&diff) {
                    diff_counts[diff] += 1;
                } else if (2..=8).contains(&count) {
                    diff_counts[count] += 1;
                }
                prev_spaces = count;
            } else {
                prev_spaces = 0;
            }
        }

        if tab_lines == 0 && space_lines == 0 {
            return None;
        }
        if tab_lines > space_lines {
            return Some((false, 4));
        }

        // Prefer common widths (2, 4, 8, 3) based on highest frequency of indent deltas
        let mut best_width = 4usize;
        let mut best_score = 0usize;
        for width in [2usize, 4, 3, 8, 6] {
            let score = diff_counts[width];
            if score > best_score {
                best_score = score;
                best_width = width;
            }
        }
        Some((true, best_width))
    }

    /// Find matching bracket pair `(open_or_here, matched)` near `char_idx`.
    /// Capped at 100,000 characters scan to stay instant on huge files.
    pub fn find_matching_bracket(&self, char_idx: usize) -> Option<(usize, usize)> {
        const MAX_SCAN: usize = 100_000;
        let len = self.len_chars();
        if len == 0 {
            return None;
        }

        let candidates = [
            if char_idx < len { Some(char_idx) } else { None },
            if char_idx > 0 {
                Some(char_idx - 1)
            } else {
                None
            },
        ];

        for pos in candidates.into_iter().flatten() {
            let ch = self.rope.char(pos);
            let (target, forward) = match ch {
                '(' => (')', true),
                '[' => (']', true),
                '{' => ('}', true),
                ')' => ('(', false),
                ']' => ('[', false),
                '}' => ('{', false),
                _ => continue,
            };

            let mut depth = 1usize;
            if forward {
                let end = (pos + MAX_SCAN).min(len);
                for i in (pos + 1)..end {
                    let c = self.rope.char(i);
                    if c == ch {
                        depth += 1;
                    } else if c == target {
                        depth -= 1;
                        if depth == 0 {
                            return Some((pos, i));
                        }
                    }
                }
            } else {
                let start = pos.saturating_sub(MAX_SCAN);
                for i in (start..pos).rev() {
                    let c = self.rope.char(i);
                    if c == ch {
                        depth += 1;
                    } else if c == target {
                        depth -= 1;
                        if depth == 0 {
                            return Some((pos, i));
                        }
                    }
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_line_col_conversions() {
        let buf = TextBuffer::from_str("hello\nworld\nrust");
        assert_eq!(buf.len_lines(), 3);
        assert_eq!(buf.line_col_to_char(1, 2), 8);
        assert_eq!(buf.char_to_line_col(8), (1, 2));
        assert_eq!(buf.line_text_no_eol(0), "hello");
        assert_eq!(buf.line_text_no_eol(2), "rust");
    }

    #[test]
    fn test_grapheme_navigation() {
        let buf = TextBuffer::from_str("a👨‍👩‍👧‍👦b");
        assert_eq!(buf.next_grapheme_boundary(0), 1);
        let after_emoji = buf.next_grapheme_boundary(1);
        assert_eq!(buf.char_at(after_emoji), Some('b'));
        assert_eq!(buf.prev_grapheme_boundary(after_emoji), 1);
    }

    #[test]
    fn test_detect_indentation() {
        let two_spaces = TextBuffer::from_str("fn a() {\n  let x = 1;\n    let y = 2;\n}\n");
        assert_eq!(two_spaces.detect_indentation(), Some((true, 2)));

        let tabs = TextBuffer::from_str("fn a() {\n\tlet x = 1;\n\t\tlet y = 2;\n}\n");
        assert_eq!(tabs.detect_indentation(), Some((false, 4)));
    }

    #[test]
    fn test_bracket_matching() {
        let buf = TextBuffer::from_str("fn f(a: (i32, i32)) { }");
        assert_eq!(buf.find_matching_bracket(4), Some((4, 18)));
        assert_eq!(buf.find_matching_bracket(18), Some((18, 4)));
        assert_eq!(buf.find_matching_bracket(20), Some((20, 22)));
    }
}
