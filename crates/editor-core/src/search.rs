use regex::RegexBuilder;
use ropey::Rope;

use crate::buffer::TextBuffer;
use crate::selection::SelectionSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CancellableSearchError {
    Cancelled,
    Regex(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    pub wrap_around: bool,
    pub in_selection: bool,
    pub preserve_case: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            case_sensitive: false,
            whole_word: false,
            regex: false,
            wrap_around: true,
            in_selection: false,
            preserve_case: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchMatch {
    /// Start char index (inclusive).
    pub start: usize,
    /// End char index (exclusive).
    pub end: usize,
}

enum CompiledQuery {
    Standard(regex::Regex),
    Fancy(fancy_regex::Regex),
}

impl CompiledQuery {
    fn compile(query: &str, options: &SearchOptions) -> Result<Self, String> {
        let mut pattern = if options.regex {
            query.to_string()
        } else {
            regex::escape(query)
        };
        if options.whole_word {
            pattern = format!(r"\b(?:{})\b", pattern);
        }

        // Fast linear-time `regex` first; fall back to `fancy-regex` for lookarounds/backreferences.
        match RegexBuilder::new(&pattern)
            .case_insensitive(!options.case_sensitive)
            .multi_line(true)
            .build()
        {
            Ok(re) => Ok(Self::Standard(re)),
            Err(std_err) => {
                if !options.regex {
                    return Err(std_err.to_string());
                }
                let mut fb = fancy_regex::RegexBuilder::new(&pattern);
                fb.case_insensitive(!options.case_sensitive);
                fb.multi_line(true);
                fb.build().map(Self::Fancy).map_err(|e| e.to_string())
            }
        }
    }

    fn find_byte_ranges(
        &self,
        haystack: &str,
        max_matches: usize,
    ) -> Result<Vec<(usize, usize)>, String> {
        self.find_byte_ranges_cancellable(haystack, max_matches, &|| false)
            .map_err(|e| match e {
                CancellableSearchError::Regex(e) => e,
                CancellableSearchError::Cancelled => "search cancelled".into(),
            })
    }

    fn find_byte_ranges_cancellable(
        &self,
        haystack: &str,
        max_matches: usize,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<(usize, usize)>, CancellableSearchError> {
        let mut out = Vec::new();
        match self {
            Self::Standard(re) => {
                for (i, m) in re.find_iter(haystack).enumerate() {
                    if (i & 255) == 0 && is_cancelled() {
                        return Err(CancellableSearchError::Cancelled);
                    }
                    out.push((m.start(), m.end()));
                    if out.len() >= max_matches {
                        break;
                    }
                }
            }
            Self::Fancy(re) => {
                for (i, res) in re.find_iter(haystack).enumerate() {
                    if (i & 63) == 0 && is_cancelled() {
                        return Err(CancellableSearchError::Cancelled);
                    }
                    // E.g. the backtracking limit: an incomplete list must not pass for all matches
                    let m = res.map_err(|e| CancellableSearchError::Regex(e.to_string()))?;
                    out.push((m.start(), m.end()));
                    if out.len() >= max_matches {
                        break;
                    }
                }
            }
        }
        Ok(out)
    }

    /// Replacement text for the match at bytes `start..end` of `haystack`. Groups are captured in
    /// place, because lookarounds, `^` and `\b` depend on the text around the match.
    fn expand_replacement(
        &self,
        haystack: &str,
        (start, end): (usize, usize),
        replace_with: &str,
        options: &SearchOptions,
    ) -> Result<String, String> {
        let raw = if !options.regex {
            replace_with.to_string()
        } else {
            let template = unescape_regex_replacement(replace_with);
            let mut dst = String::new();
            let found = match self {
                Self::Standard(re) => re.captures_at(haystack, start).map(|caps| {
                    caps.expand(&template, &mut dst);
                    caps.get_match().range()
                }),
                Self::Fancy(re) => re
                    .captures_from_pos(haystack, start)
                    .map_err(|e| e.to_string())?
                    .and_then(|caps| {
                        caps.expand(&template, &mut dst);
                        caps.get(0).map(|m| m.start()..m.end())
                    }),
            };
            if found != Some(start..end) {
                return Err("the text no longer matches the search".into());
            }
            dst
        };

        // The buffer holds only `\n`; saving writes the file's own line endings
        let raw = if raw.contains('\r') {
            raw.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            raw
        };
        Ok(if options.preserve_case {
            apply_preserve_case(&haystack[start..end], &raw)
        } else {
            raw
        })
    }
}

/// Supports `\n`, `\t`, `\r` (a line break as well), `\\`, and `\1`..`\9` (converted to `${1}` for `regex` crate).
fn unescape_regex_replacement(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.peek().copied() {
                Some('n') => {
                    chars.next();
                    out.push('\n');
                }
                Some('r') => {
                    chars.next();
                    out.push('\r');
                }
                Some('t') => {
                    chars.next();
                    out.push('\t');
                }
                Some('\\') => {
                    chars.next();
                    out.push('\\');
                }
                Some(d) if d.is_ascii_digit() => {
                    chars.next();
                    out.push_str("${");
                    out.push(d);
                    out.push('}');
                }
                _ => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Sublime-style Preserve Case replacement:
/// - `FOO` -> `BAR`
/// - `foo` -> `bar`
/// - `Foo` -> `Bar`
/// - `Foo Bar` -> `Baz Qux`
pub fn apply_preserve_case(original: &str, replacement: &str) -> String {
    if original.is_empty() || replacement.is_empty() {
        return replacement.to_string();
    }

    let alpha_chars: Vec<char> = original.chars().filter(|c| c.is_alphabetic()).collect();
    if alpha_chars.is_empty() {
        return replacement.to_string();
    }

    if alpha_chars.iter().all(|c| c.is_uppercase()) && alpha_chars.len() > 1 {
        return replacement.to_uppercase();
    }
    if alpha_chars.iter().all(|c| c.is_lowercase()) {
        return replacement.to_lowercase();
    }

    // Check if Title Case (every word begins with uppercase, rest lowercase)
    let is_title = original.split_whitespace().all(|w| {
        let mut cs = w.chars().filter(|c| c.is_alphabetic());
        match cs.next() {
            Some(first) => first.is_uppercase() && cs.all(|c| c.is_lowercase()),
            None => true,
        }
    });

    if is_title {
        let mut out = String::with_capacity(replacement.len());
        let mut cap_next = true;
        for c in replacement.chars() {
            if c.is_whitespace() || c == '_' || c == '-' {
                cap_next = true;
                out.push(c);
            } else if cap_next && c.is_alphabetic() {
                for uc in c.to_uppercase() {
                    out.push(uc);
                }
                cap_next = false;
            } else {
                for lc in c.to_lowercase() {
                    out.push(lc);
                }
                if c.is_alphabetic() {
                    cap_next = false;
                }
            }
        }
        return out;
    }

    // Fallback: match case of first alphabetic character if single-char uppercase
    if alpha_chars.len() == 1 && alpha_chars[0].is_uppercase() {
        return replacement.to_uppercase();
    }

    replacement.to_string()
}

pub const MAX_FIND_MATCHES: usize = 100_000;

/// Find all matches in `buffer` (optionally restricted to `scopes` when `in_selection` is true).
pub fn find_all(
    buffer: &TextBuffer,
    query: &str,
    options: &SearchOptions,
    scopes: Option<&[(usize, usize)]>,
) -> Result<Vec<SearchMatch>, String> {
    find_all_with_limit(buffer, query, options, scopes, MAX_FIND_MATCHES)
}

/// Like [`find_all`] with an explicit cap; Replace All passes `usize::MAX`.
pub fn find_all_with_limit(
    buffer: &TextBuffer,
    query: &str,
    options: &SearchOptions,
    scopes: Option<&[(usize, usize)]>,
    limit: usize,
) -> Result<Vec<SearchMatch>, String> {
    if query.is_empty() {
        return Ok(Vec::new());
    }

    let compiled = CompiledQuery::compile(query, options)?;

    if let Some(ranges) = scopes {
        let mut results = Vec::new();
        for &(start_char, end_char) in ranges {
            if start_char >= end_char {
                continue;
            }
            let slice_str = buffer.slice_to_string(start_char, end_char);
            let base_byte = buffer.char_to_byte(start_char);
            let remaining = limit.saturating_sub(results.len());
            if remaining == 0 {
                break;
            }
            for (bs, be) in compiled.find_byte_ranges(&slice_str, remaining)? {
                let cs = buffer.byte_to_char(base_byte + bs);
                let ce = buffer.byte_to_char(base_byte + be);
                results.push(SearchMatch { start: cs, end: ce });
            }
        }
        return Ok(results);
    }

    let text = buffer.to_string_full();
    let byte_ranges = compiled.find_byte_ranges(&text, limit)?;
    let mut results = Vec::with_capacity(byte_ranges.len());
    for (bs, be) in byte_ranges {
        results.push(SearchMatch {
            start: buffer.byte_to_char(bs),
            end: buffer.byte_to_char(be),
        });
    }
    Ok(results)
}

fn query_may_span_newlines(query: &str, options: &SearchOptions) -> bool {
    if query.contains('\n') || query.contains('\r') {
        return true;
    }
    if options.regex {
        query.contains(r"\n")
            || query.contains(r"\r")
            || query.contains(r"\s")
            || query.contains(r"\S")
            || query.contains(r"\W")
            || query.contains("[^")
            || query.contains("(?s")
    } else {
        false
    }
}

/// Non-blocking, chunked & cancellable search directly over an $O(1)$-cloned `ropey::Rope` snapshot.
/// Checks `is_cancelled()` every ~256 KB batch and every 64–256 regex matches so stale searches abort in `< 1 ms`.
pub fn find_all_in_rope_cancellable(
    rope: &Rope,
    query: &str,
    options: &SearchOptions,
    scopes: Option<&[(usize, usize)]>,
    max_limit: usize,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<Vec<SearchMatch>, CancellableSearchError> {
    if query.is_empty() || max_limit == 0 {
        return Ok(Vec::new());
    }
    if is_cancelled() {
        return Err(CancellableSearchError::Cancelled);
    }

    let compiled = CompiledQuery::compile(query, options).map_err(CancellableSearchError::Regex)?;
    let limit = max_limit.min(MAX_FIND_MATCHES);

    if let Some(ranges) = scopes {
        let total_chars = rope.len_chars();
        let mut results = Vec::new();
        for &(raw_s, raw_e) in ranges {
            if is_cancelled() {
                return Err(CancellableSearchError::Cancelled);
            }
            let start_char = raw_s.min(total_chars);
            let end_char = raw_e.min(total_chars);
            if start_char >= end_char {
                continue;
            }
            let slice_str = rope.slice(start_char..end_char).to_string();
            let base_byte = rope.char_to_byte(start_char);
            let remaining = limit.saturating_sub(results.len());
            if remaining == 0 {
                break;
            }
            for (bs, be) in
                compiled.find_byte_ranges_cancellable(&slice_str, remaining, is_cancelled)?
            {
                let cs = rope.byte_to_char(base_byte + bs);
                let ce = rope.byte_to_char(base_byte + be);
                results.push(SearchMatch { start: cs, end: ce });
            }
        }
        return Ok(results);
    }

    let total_lines = rope.len_lines();
    if total_lines == 0 || rope.len_bytes() == 0 {
        return Ok(Vec::new());
    }

    // Fast batched line-window scan when matches cannot cross `\n` (avoids 50-200 MB contiguous String allocation!)
    if !query_may_span_newlines(query, options) {
        const TARGET_BATCH_BYTES: usize = 256 * 1024;
        let mut results = Vec::new();
        let mut line_idx = 0usize;
        let mut scratch = String::new();

        while line_idx < total_lines && results.len() < limit {
            if is_cancelled() {
                return Err(CancellableSearchError::Cancelled);
            }
            let batch_start_char = rope.line_to_char(line_idx);
            let batch_start_byte = rope.char_to_byte(batch_start_char);
            let mut batch_end_line = line_idx;
            let mut batch_bytes = 0usize;

            while batch_end_line < total_lines {
                let lb = rope.line(batch_end_line).len_bytes();
                if batch_bytes > 0 && batch_bytes + lb > TARGET_BATCH_BYTES {
                    break;
                }
                batch_bytes += lb;
                batch_end_line += 1;
                if batch_bytes >= TARGET_BATCH_BYTES {
                    break;
                }
            }

            let batch_end_char = if batch_end_line >= total_lines {
                rope.len_chars()
            } else {
                rope.line_to_char(batch_end_line)
            };

            scratch.clear();
            for chunk in rope.slice(batch_start_char..batch_end_char).chunks() {
                scratch.push_str(chunk);
            }

            let remaining = limit.saturating_sub(results.len());
            for (bs, be) in
                compiled.find_byte_ranges_cancellable(&scratch, remaining, is_cancelled)?
            {
                results.push(SearchMatch {
                    start: rope.byte_to_char(batch_start_byte + bs),
                    end: rope.byte_to_char(batch_start_byte + be),
                });
            }

            line_idx = batch_end_line;
        }
        return Ok(results);
    }

    // Multi-line query path: overlapping 2 MB line-aligned windows (64 KB overlap) so even huge files stay cancellable
    const WINDOW_BYTES: usize = 2 * 1024 * 1024;
    const OVERLAP_BYTES: usize = 64 * 1024;

    if rope.len_bytes() <= WINDOW_BYTES {
        let text = rope.to_string();
        if is_cancelled() {
            return Err(CancellableSearchError::Cancelled);
        }
        let byte_ranges = compiled.find_byte_ranges_cancellable(&text, limit, is_cancelled)?;
        let mut results = Vec::with_capacity(byte_ranges.len());
        for (bs, be) in byte_ranges {
            results.push(SearchMatch {
                start: rope.byte_to_char(bs),
                end: rope.byte_to_char(be),
            });
        }
        return Ok(results);
    }

    let total_bytes = rope.len_bytes();
    let mut results: Vec<SearchMatch> = Vec::new();
    let mut win_start_byte = 0usize;
    let mut dedup_before_char = 0usize;
    let mut scratch = String::new();

    while win_start_byte < total_bytes && results.len() < limit {
        if is_cancelled() {
            return Err(CancellableSearchError::Cancelled);
        }
        let start_line = rope.byte_to_line(win_start_byte);
        let actual_start_char = rope.line_to_char(start_line);
        let actual_start_byte = rope.char_to_byte(actual_start_char);

        let raw_end_byte = (actual_start_byte + WINDOW_BYTES).min(total_bytes);
        let actual_end_char = if raw_end_byte >= total_bytes {
            rope.len_chars()
        } else {
            let end_line = rope.byte_to_line(raw_end_byte);
            let lc = rope.line_to_char(end_line);
            if lc > actual_start_char {
                lc
            } else {
                rope.byte_to_char(raw_end_byte)
            }
        };
        let actual_end_byte = rope.char_to_byte(actual_end_char);

        scratch.clear();
        for chunk in rope.slice(actual_start_char..actual_end_char).chunks() {
            scratch.push_str(chunk);
        }

        let remaining = limit.saturating_sub(results.len());
        for (bs, be) in compiled.find_byte_ranges_cancellable(&scratch, remaining, is_cancelled)? {
            let cs = rope.byte_to_char(actual_start_byte + bs);
            let ce = rope.byte_to_char(actual_start_byte + be);
            if cs >= dedup_before_char || results.last().map(|m| m.end <= cs).unwrap_or(true) {
                if results
                    .last()
                    .map(|m| m.start == cs && m.end == ce)
                    .unwrap_or(false)
                {
                    continue;
                }
                results.push(SearchMatch { start: cs, end: ce });
                if results.len() >= limit {
                    break;
                }
            }
        }

        if actual_end_byte >= total_bytes {
            break;
        }
        dedup_before_char = rope.byte_to_char(actual_end_byte.saturating_sub(OVERLAP_BYTES / 2));
        let next_start = actual_end_byte.saturating_sub(OVERLAP_BYTES);
        win_start_byte = if next_start <= actual_start_byte {
            actual_end_byte
        } else {
            next_start
        };
    }

    Ok(results)
}

/// Compute the replacement for each of `matches`, which must come from [`find_all`] (or
/// [`find_all_with_limit`]) with the same query, options and `scopes`.
pub fn compute_replacements(
    buffer: &TextBuffer,
    matches: &[SearchMatch],
    query: &str,
    replace_with: &str,
    options: &SearchOptions,
    scopes: Option<&[(usize, usize)]>,
) -> Result<Vec<String>, String> {
    let compiled = CompiledQuery::compile(query, options)?;
    // Only regexes look beyond the match itself
    if !options.regex {
        return matches
            .iter()
            .map(|m| {
                let text = buffer.slice_to_string(m.start, m.end);
                compiled.expand_replacement(&text, (0, text.len()), replace_with, options)
            })
            .collect();
    }

    // Expand against exactly the text that was searched
    let whole = [(0, buffer.len_chars())];
    let ranges = scopes.unwrap_or(&whole);
    let mut out = Vec::with_capacity(matches.len());
    let mut todo = matches.iter().peekable();
    for &(start, end) in ranges {
        if !todo
            .peek()
            .is_some_and(|m| m.start >= start && m.end <= end)
        {
            continue;
        }
        let text = buffer.slice_to_string(start, end);
        let base = buffer.char_to_byte(start);
        while let Some(m) = todo.next_if(|m| m.start >= start && m.end <= end) {
            let span = (
                buffer.char_to_byte(m.start) - base,
                buffer.char_to_byte(m.end) - base,
            );
            out.push(compiled.expand_replacement(&text, span, replace_with, options)?);
        }
    }
    if todo.next().is_some() {
        return Err("a match lies outside the searched text".into());
    }
    Ok(out)
}

/// Find index of next match at or after `from_char` (or strictly after if `strict`).
pub fn find_next_index(
    matches: &[SearchMatch],
    from_char: usize,
    wrap_around: bool,
) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    if let Some(idx) = matches.iter().position(|m| m.start >= from_char) {
        Some(idx)
    } else if wrap_around {
        Some(0)
    } else {
        None
    }
}

/// Find index of previous match starting strictly before `from_char`.
pub fn find_prev_index(
    matches: &[SearchMatch],
    from_char: usize,
    wrap_around: bool,
) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    if let Some(idx) = matches.iter().rposition(|m| m.start < from_char) {
        Some(idx)
    } else if wrap_around {
        Some(matches.len() - 1)
    } else {
        None
    }
}

/// Smart Highlighting: when a single word/token is selected (no newlines, <= 128 chars),
/// return all other occurrences in the buffer (capped for performance).
pub fn find_smart_highlights(
    buffer: &TextBuffer,
    selections: &SelectionSet,
    is_large_file: bool,
) -> Vec<SearchMatch> {
    if is_large_file || selections.len() != 1 {
        return Vec::new();
    }
    let sel = selections.primary();
    if sel.is_empty() || sel.len() > 128 {
        return Vec::new();
    }
    let selected = buffer.slice_to_string(sel.start(), sel.end());
    if selected.trim().is_empty() || selected.contains('\n') {
        return Vec::new();
    }
    let is_word = selected.chars().all(TextBuffer::is_word_char);
    let opts = SearchOptions {
        case_sensitive: true,
        whole_word: is_word,
        regex: false,
        wrap_around: true,
        in_selection: false,
        preserve_case: false,
    };
    find_all(buffer, &selected, &opts, None)
        .unwrap_or_default()
        .into_iter()
        .take(2000)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_preserve_case() {
        assert_eq!(apply_preserve_case("foo", "bar"), "bar");
        assert_eq!(apply_preserve_case("FOO", "bar"), "BAR");
        assert_eq!(apply_preserve_case("Foo", "bar"), "Bar");
        assert_eq!(apply_preserve_case("Hello World", "good bye"), "Good Bye");
    }

    #[test]
    fn test_find_and_regex_backref() {
        let buf = TextBuffer::from_str("foo_1 bar_2 foo_3");
        let opts = SearchOptions {
            regex: true,
            ..Default::default()
        };
        let matches = find_all(&buf, r"foo_(\d+)", &opts, None).unwrap();
        assert_eq!(matches.len(), 2);
        let reps =
            compute_replacements(&buf, &matches, r"foo_(\d+)", r"baz_\1", &opts, None).unwrap();
        assert_eq!(reps, ["baz_1", "baz_3"]);
    }

    #[test]
    fn test_find_whole_word() {
        let buf = TextBuffer::from_str("cat scatter cat_1 cat");
        let opts = SearchOptions {
            whole_word: true,
            ..Default::default()
        };
        let matches = find_all(&buf, "cat", &opts, None).unwrap();
        assert_eq!(matches.len(), 2);
    }
}
