//! In-document search, match navigation and atomic replacement state.

use std::collections::VecDeque;
use std::ops::Range;

use lume_core::{Change, EditKind, Selection, Transaction};
use lume_render::Color;
use ropey::{Rope, RopeSlice};

use crate::document_edit::DocumentEdit;

/// Options controlling in-document find and replace.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    /// Whether matching distinguishes uppercase and lowercase letters.
    pub case_sensitive: bool,
    /// Whether matches must start and end on word boundaries.
    pub whole_word: bool,
}

/// One search hit in the document body (excluding any leading UTF-8 BOM).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchMatch {
    /// UTF-8 byte range in the document body.
    pub bytes: Range<usize>,
    /// Unicode scalar (`char`) range in the document body.
    pub chars: Range<usize>,
}

/// Active search query and cached match list synchronized with document revisions.
#[derive(Default)]
pub(crate) struct SearchState {
    query: String,
    options: SearchOptions,
    matches: Vec<SearchMatch>,
    active: Option<usize>,
    revision: u64,
    pattern: SearchPattern,
}

impl SearchState {
    pub(crate) fn query(&self) -> &str {
        &self.query
    }

    pub(crate) fn options(&self) -> SearchOptions {
        self.options
    }

    pub(crate) fn matches(&self) -> &[SearchMatch] {
        &self.matches
    }

    pub(crate) fn active(&self) -> Option<usize> {
        self.active.filter(|&i| i < self.matches.len())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.query.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        self.query.clear();
        self.matches = Vec::new();
        self.pattern = SearchPattern::default();
        self.active = None;
    }

    pub(crate) fn set_query(
        &mut self,
        text: &Rope,
        revision: u64,
        query: &str,
        options: SearchOptions,
        anchor_char: usize,
    ) -> usize {
        if self.query != query || self.options != options {
            self.query.clear();
            self.query.push_str(query);
            self.options = options;
            self.pattern = SearchPattern::new(query, options);
            self.rebuild(text, revision);
        } else {
            self.sync(text, revision, None);
        }
        self.set_active_from(anchor_char, false);
        self.matches.len()
    }

    pub(crate) fn sync(&mut self, text: &Rope, revision: u64, anchor_char: Option<usize>) {
        let target = anchor_char.or_else(|| self.active_match().map(|m| m.chars.start));
        if self.revision != revision {
            self.rebuild(text, revision);
        } else if anchor_char.is_none() {
            return;
        }
        self.set_active_from(target.unwrap_or(0), false);
    }

    fn rebuild(&mut self, text: &Rope, revision: u64) {
        self.matches.clear();
        self.pattern.scan(text.slice(..), 0, 0, &mut self.matches);
        self.release_excess_matches();
        self.revision = revision;
    }

    fn release_excess_matches(&mut self) {
        // Retain a modest buffer while typing. Release results for old broad
        // queries after narrowing the search or deleting most of the hits.
        if self.matches.capacity() > self.matches.len().saturating_mul(4).max(256) {
            self.matches.shrink_to_fit();
        }
    }

    pub(crate) fn update_after_edit(
        &mut self,
        text: &Rope,
        revision: u64,
        edit: Option<&DocumentEdit>,
    ) {
        let Some(edit) =
            edit.filter(|_| self.revision.wrapping_add(1) == revision && self.pattern.line_local)
        else {
            self.sync(text, revision, None);
            return;
        };

        // Include neighbors so merging or splitting a CRLF pair cannot move a
        // line boundary across cached matches. Outside this window the original
        // and updated lines are identical, modulo their byte and char offsets.
        let begin_line = text.char_to_line(edit.start_char.saturating_sub(1));
        let end_char = text.byte_to_char(edit.after_bytes.end);
        let end_line = text.char_to_line((end_char + 1).min(text.len_chars()));
        let begin = text.line_to_char(begin_line);
        let end = text.line_to_char(end_line + 1);
        let begin_byte = text.line_to_byte(begin_line);
        let end_byte = text.line_to_byte(end_line + 1);
        let old_end = end - (end_char - edit.start_char) + edit.removed_chars;
        let old_end_byte = end_byte - edit.after_bytes.len() + edit.before_bytes.len();
        let old_edit_end = edit.start_char + edit.removed_chars;

        let target = self.active_match().map_or(0, |hit| {
            let old_start = hit.chars.start;
            if old_start >= old_edit_end {
                end_char + (old_start - old_edit_end)
            } else {
                old_start.min(edit.start_char)
            }
        });

        let first = self
            .matches
            .partition_point(|hit| hit.bytes.end <= begin_byte);
        let last = self
            .matches
            .partition_point(|hit| hit.bytes.start < old_end_byte);
        if end_byte != old_end_byte || end != old_end {
            for hit in &mut self.matches[last..] {
                hit.bytes = (end_byte + (hit.bytes.start - old_end_byte))
                    ..(end_byte + (hit.bytes.end - old_end_byte));
                hit.chars = (end + (hit.chars.start - old_end))..(end + (hit.chars.end - old_end));
            }
        }

        let mut refreshed = Vec::new();
        self.pattern
            .scan(text.slice(begin..end), begin_byte, begin, &mut refreshed);
        self.matches.splice(first..last, refreshed);
        self.release_excess_matches();
        self.revision = revision;
        self.set_active_from(target, false);
    }

    pub(crate) fn set_active_from(&mut self, anchor_char: usize, wrap: bool) {
        let index = self
            .matches
            .partition_point(|hit| hit.chars.start < anchor_char);
        self.active = if self.matches.is_empty() {
            None
        } else if wrap && index == self.matches.len() {
            Some(0)
        } else {
            Some(index.min(self.matches.len() - 1))
        };
    }

    pub(crate) fn step_next(&mut self, current_selection: Selection) -> Option<Selection> {
        if self.matches.is_empty() {
            self.active = None;
            return None;
        }
        let next = if let Some(idx) = self.active()
            && self.matches[idx].chars == current_selection.range()
        {
            (idx + 1) % self.matches.len()
        } else {
            let after = current_selection.to();
            let pos = self.matches.partition_point(|m| m.chars.start < after);
            if pos < self.matches.len() { pos } else { 0 }
        };
        self.active = Some(next);
        let range = &self.matches[next].chars;
        Some(Selection::new(range.start, range.end))
    }

    pub(crate) fn step_prev(&mut self, current_selection: Selection) -> Option<Selection> {
        if self.matches.is_empty() {
            self.active = None;
            return None;
        }
        let prev = if let Some(idx) = self.active()
            && self.matches[idx].chars == current_selection.range()
        {
            if idx == 0 {
                self.matches.len() - 1
            } else {
                idx - 1
            }
        } else {
            let before = current_selection.from();
            let pos = self.matches.partition_point(|m| m.chars.start < before);
            if pos > 0 {
                pos - 1
            } else {
                self.matches.len() - 1
            }
        };
        self.active = Some(prev);
        let range = &self.matches[prev].chars;
        Some(Selection::new(range.start, range.end))
    }

    pub(crate) fn active_match(&self) -> Option<&SearchMatch> {
        self.active().and_then(|i| self.matches.get(i))
    }

    /// Yields matches overlapping a visible byte range in document order.
    pub(crate) fn overlapping_bytes(
        &self,
        range: Range<usize>,
    ) -> impl Iterator<Item = (&SearchMatch, bool)> {
        let first = self.matches.partition_point(|m| m.bytes.end <= range.start);
        let active = self.active();
        self.matches[first..]
            .iter()
            .take_while(move |m| m.bytes.start < range.end && !range.is_empty())
            .enumerate()
            .map(move |(offset, m)| (m, Some(first + offset) == active))
    }

    pub(crate) fn plan_replace_all(
        &self,
        text: &Rope,
        before: Selection,
        replacement: &str,
    ) -> Option<(Transaction, usize)> {
        if self.matches.is_empty() {
            return None;
        }
        let count = self.matches.len();
        let rep_chars = replacement.chars().count();
        let mut changes = Vec::new();
        // Apply in reverse so earlier offsets stay valid. Consecutive changed
        // matches can share one undo change, and identical hits need no entry.
        let mut hits = self.matches.iter().rev().peekable();
        while let Some(hit) = hits.next() {
            if text.slice(hit.chars.clone()) == replacement {
                continue;
            }
            let mut start = hit.chars.start;
            let mut run_len = 1;
            while let Some(next) = hits.peek()
                && next.chars.end == start
                && text.slice(next.chars.clone()) != replacement
            {
                start = next.chars.start;
                run_len += 1;
                hits.next();
            }
            changes.push(Change {
                start,
                removed: text.slice(start..hit.chars.end).to_string(),
                inserted: replacement.repeat(run_len),
            });
        }
        let first_start = self.matches[0].chars.start;
        let after = Selection::point(first_start + rep_chars);
        Some((
            Transaction::new(changes, before, after, EditKind::Other),
            count,
        ))
    }
}

/// Colors for regular and active search match highlights in light and dark themes.
pub(crate) fn search_colors(dark: bool) -> (Color, Color) {
    if dark {
        (
            Color::hex(0xf59f00).alpha(0.30),
            Color::hex(0xff922b).alpha(0.58),
        )
    } else {
        (
            Color::hex(0xffd43b).alpha(0.38),
            Color::hex(0xff922b).alpha(0.62),
        )
    }
}

/// Yield the same lowercase expansion for the query and for each source scalar.
fn search_chars(ch: char, case_sensitive: bool) -> impl Iterator<Item = char> {
    case_sensitive.then_some(ch).into_iter().chain(
        (!case_sensitive)
            .then(|| ch.to_lowercase())
            .into_iter()
            .flatten(),
    )
}

/// For each prefix, record the longest proper suffix that is also a prefix.
/// A mismatch can then resume without rescanning characters in the document.
fn prefix_table(needle: &[char]) -> Vec<usize> {
    let mut table = vec![0; needle.len()];
    let mut matched = 0;
    for (index, &ch) in needle.iter().enumerate().skip(1) {
        while matched > 0 && ch != needle[matched] {
            matched = table[matched - 1];
        }
        if ch == needle[matched] {
            matched += 1;
        }
        table[index] = matched;
    }
    table
}

struct MatchStart {
    byte: usize,
    char_index: usize,
    after_word: bool,
}

#[derive(Default)]
struct SearchPattern {
    needle: Vec<char>,
    table: Vec<usize>,
    options: SearchOptions,
    line_local: bool,
}

impl SearchPattern {
    fn new(query: &str, options: SearchOptions) -> Self {
        let needle: Vec<_> = query
            .chars()
            .flat_map(|ch| search_chars(ch, options.case_sensitive))
            .collect();
        let table = prefix_table(&needle);
        let line_local =
            !query.contains(['\r', '\n', '\x0b', '\x0c', '\u{85}', '\u{2028}', '\u{2029}']);
        Self {
            needle,
            table,
            options,
            line_local,
        }
    }

    fn scan(
        &self,
        text: RopeSlice<'_>,
        byte_base: usize,
        char_base: usize,
        matches: &mut Vec<SearchMatch>,
    ) {
        let needle = &self.needle;
        if needle.is_empty() || text.len_bytes() == 0 {
            return;
        }
        // Keep source positions for only the last needle.len() comparison units.
        // Continuations of an expanding lowercase mapping cannot start a match.
        let mut starts = VecDeque::with_capacity(needle.len().min(text.len_bytes()));
        let mut matched = 0;
        let mut byte = byte_base;
        let mut after_word = false;
        let mut source = text.chars().enumerate().peekable();
        while let Some((char_index, original)) = source.next() {
            let end = byte + original.len_utf8();
            let mut units = search_chars(original, self.options.case_sensitive)
                .enumerate()
                .peekable();
            while let Some((part, unit)) = units.next() {
                if starts.len() == needle.len() {
                    starts.pop_front();
                }
                starts.push_back((part == 0).then_some(MatchStart {
                    byte,
                    char_index: char_base + char_index,
                    after_word,
                }));
                while matched > 0 && unit != needle[matched] {
                    matched = self.table[matched - 1];
                }
                if unit == needle[matched] {
                    matched += 1;
                }
                if matched != needle.len() {
                    continue;
                }

                if let Some(Some(start)) = starts.front()
                    && units.peek().is_none()
                    && (!self.options.whole_word
                        || (!start.after_word
                            && source.peek().is_none_or(|&(_, ch)| !is_word_char(ch))))
                {
                    matches.push(SearchMatch {
                        bytes: start.byte..end,
                        chars: start.char_index..char_base + char_index + 1,
                    });
                    matched = 0;
                } else if self.options.case_sensitive {
                    // Literal search consumed non-overlapping candidates before
                    // checking word boundaries. Keep that behavior.
                    matched = 0;
                } else {
                    matched = self.table[matched - 1];
                }
            }
            byte = end;
            after_word = self.options.whole_word && is_word_char(original);
        }
    }
}

#[cfg(test)]
fn find_matches(text: &Rope, query: &str, options: SearchOptions) -> Vec<SearchMatch> {
    let mut matches = Vec::new();
    SearchPattern::new(query, options).scan(text.slice(..), 0, 0, &mut matches);
    matches
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_spans_rope_chunks_with_both_offset_units_intact() {
        let source: String = (0..400)
            .map(|i| format!("{i:04} 甲乙İ\r\n猫狗\n"))
            .collect();
        let rope = Rope::from_str(&source);
        let boundary = rope.chunks().next().unwrap().len();
        assert!(boundary < rope.len_bytes());
        let chunk_boundary = rope.byte_to_char(boundary);
        let chars = chunk_boundary - 9..chunk_boundary + 9;
        let bytes = rope.char_to_byte(chars.start)..rope.char_to_byte(chars.end);
        let literal = &source[bytes.clone()];
        for case_sensitive in [true, false] {
            let query = if case_sensitive {
                literal.to_owned()
            } else {
                literal.to_lowercase()
            };
            let matches = find_matches(
                &rope,
                &query,
                SearchOptions {
                    case_sensitive,
                    whole_word: false,
                },
            );
            assert_eq!(
                matches,
                [SearchMatch {
                    bytes: bytes.clone(),
                    chars: chars.clone()
                }]
            );
        }
    }

    #[test]
    fn visible_range_keeps_crossing_matches_and_global_active_index() {
        let rope = Rope::from_str("猫狗 猫狗 猫狗");
        let mut search = SearchState::default();
        search.set_query(&rope, 0, "猫狗", SearchOptions::default(), 3);

        let visible = search
            .overlapping_bytes(7..16)
            .map(|(hit, active)| (hit.bytes.clone(), active))
            .collect::<Vec<_>>();
        assert_eq!(visible, [(7..13, true), (14..20, false)]);
        assert!(search.overlapping_bytes(6..7).next().is_none());
        assert!(search.overlapping_bytes(8..8).next().is_none());
    }

    #[test]
    fn incremental_edits_match_full_scans_at_line_and_unicode_boundaries() {
        let original = Rope::from_str("cat\r\naaaa cat\rİx cat\r\n猫catX\ncat cat\n");
        let options = [
            SearchOptions::default(),
            SearchOptions {
                case_sensitive: true,
                whole_word: false,
            },
            SearchOptions {
                case_sensitive: false,
                whole_word: true,
            },
            SearchOptions {
                case_sensitive: true,
                whole_word: true,
            },
        ];
        for query in ["cat", "aa", "i\u{307}", "猫", "cat\r\na"] {
            for option in options {
                for start in 0..=original.len_chars() {
                    let nearby = start..=(start + 3).min(original.len_chars());
                    for end in nearby.chain([original.len_chars()]) {
                        for insert in ["", "猫 cat", "aa", "İ", "\n", "\r", "\r\n"] {
                            let mut rope = original.clone();
                            let mut search = SearchState::default();
                            search.set_query(&rope, 1, query, option, 0);
                            let removed = rope.slice(start..end).to_string();
                            let edit = DocumentEdit::new(&rope, start, &removed, insert);
                            rope.remove(start..end);
                            rope.insert(start, insert);
                            search.update_after_edit(&rope, 2, Some(&edit));
                            assert_eq!(
                                search.matches(),
                                find_matches(&rope, query, option),
                                "query={query:?} options={option:?} edit={start}..{end} insert={insert:?}",
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn replace_all_groups_adjacent_changes_and_skips_identical_hits() {
        let mut rope = Rope::from_str("AaaaAa\r\nA a A");
        let original = rope.to_string();
        let mut search = SearchState::default();
        assert_eq!(
            search.set_query(&rope, 1, "a", SearchOptions::default(), 0),
            9
        );
        let (tx, count) = search
            .plan_replace_all(&rope, Selection::point(0), "a")
            .unwrap();
        assert_eq!(count, 9);
        assert_eq!(tx.changes.len(), 4, "only uppercase hits need changes");
        tx.apply(&mut rope);
        let mut history = lume_core::History::default();
        history.push(tx);
        assert_eq!(rope.to_string(), "aaaaaa\r\na a a");
        assert!(history.undo(&mut rope).is_some());
        assert_eq!(rope.to_string(), original);
        assert!(history.redo(&mut rope).is_some());
        assert_eq!(rope.to_string(), "aaaaaa\r\na a a");

        search.set_query(&rope, 2, "a", SearchOptions::default(), 0);
        let (tx, count) = search
            .plan_replace_all(&rope, Selection::point(0), "猫")
            .unwrap();
        assert_eq!(count, 9);
        assert_eq!(tx.changes.len(), 4);
        assert_eq!(tx.changes.last().unwrap().inserted, "猫猫猫猫猫猫");
    }

    #[test]
    fn lowercase_expansion_is_never_partially_replaced() {
        let rope = Rope::from_str("İ i İ İX");
        let matches = find_matches(&rope, "i", SearchOptions::default());
        assert_eq!(
            matches,
            [SearchMatch {
                bytes: 3..4,
                chars: 2..3
            }]
        );
        let matches = find_matches(
            &rope,
            "i\u{307}",
            SearchOptions {
                whole_word: true,
                ..SearchOptions::default()
            },
        );
        assert_eq!(
            matches,
            [
                SearchMatch {
                    bytes: 0..2,
                    chars: 0..1
                },
                SearchMatch {
                    bytes: 5..7,
                    chars: 4..5
                },
            ]
        );
    }

    #[test]
    fn overlapping_prefixes_keep_non_overlapping_matches_and_word_checks() {
        let rope = Rope::from_str("cat_catalog CAT猫 cat 猫cat cat");
        let matches = find_matches(
            &rope,
            "cat",
            SearchOptions {
                whole_word: true,
                ..SearchOptions::default()
            },
        );
        assert_eq!(
            matches.iter().map(|m| m.chars.clone()).collect::<Vec<_>>(),
            [17..20, 26..29]
        );

        let rope = Rope::from_str("ababababa");
        let matches = find_matches(&rope, "aba", SearchOptions::default());
        assert_eq!(
            matches.iter().map(|m| m.chars.clone()).collect::<Vec<_>>(),
            [0..3, 4..7]
        );

        let rope = Rope::from_str("AAAAAB AAAAAB");
        let matches = find_matches(&rope, "aaaab", SearchOptions::default());
        assert_eq!(
            matches.iter().map(|m| m.chars.clone()).collect::<Vec<_>>(),
            [1..6, 8..13]
        );
    }
}
