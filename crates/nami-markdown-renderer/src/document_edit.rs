//! Coordinates of one contiguous edit, shared by parsing, search and layout.

use std::ops::Range;

use ropey::Rope;

pub(crate) struct DocumentEdit {
    pub before_bytes: Range<usize>,
    pub after_bytes: Range<usize>,
    pub start_char: usize,
    pub removed_chars: usize,
    inserted_chars: usize,
}

impl DocumentEdit {
    pub fn new(text: &Rope, start_char: usize, removed: &str, inserted: &str) -> Self {
        let start = text.char_to_byte(start_char);
        Self {
            before_bytes: start..start + removed.len(),
            after_bytes: start..start + inserted.len(),
            start_char,
            removed_chars: removed.chars().count(),
            inserted_chars: inserted.chars().count(),
        }
    }

    pub fn old_chars(&self) -> Range<usize> {
        self.start_char..self.start_char + self.removed_chars
    }

    pub fn old_length(&self, current: usize) -> usize {
        current - self.inserted_chars + self.removed_chars
    }
}
