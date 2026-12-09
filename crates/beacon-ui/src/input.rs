//! Single-line text editing state. Drawing is up to the caller.

/// Text with a caret, plus the IME's uncommitted composition.
///
/// The caret moves by `char`; grapheme clusters (combined emoji, some
/// Indic scripts) are not yet treated as one unit.
#[derive(Clone, Debug, Default)]
pub struct TextInput {
    text: String,
    caret: usize,
    /// Text the input method is still composing, shown at the caret.
    pub preedit: String,
}

impl TextInput {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn before_caret(&self) -> &str {
        &self.text[..self.caret]
    }

    pub fn after_caret(&self) -> &str {
        &self.text[self.caret..]
    }

    pub fn insert(&mut self, s: &str) {
        self.text.insert_str(self.caret, s);
        self.caret += s.len();
        self.preedit.clear();
    }

    fn prev(&self) -> usize {
        self.text[..self.caret].char_indices().next_back().map_or(0, |(i, _)| i)
    }

    fn next(&self) -> usize {
        self.text[self.caret..].chars().next().map_or(self.caret, |c| self.caret + c.len_utf8())
    }

    pub fn backspace(&mut self) {
        let at = self.prev();
        self.text.replace_range(at..self.caret, "");
        self.caret = at;
    }

    pub fn delete(&mut self) {
        let end = self.next();
        self.text.replace_range(self.caret..end, "");
    }

    pub fn left(&mut self) {
        self.caret = self.prev();
    }

    pub fn right(&mut self) {
        self.caret = self.next();
    }

    pub fn home(&mut self) {
        self.caret = 0;
    }

    pub fn end(&mut self) {
        self.caret = self.text.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_respects_multibyte_characters() {
        let mut t = TextInput::default();
        t.insert("çay");
        t.left();
        t.left();
        t.insert("ğ");
        assert_eq!((t.before_caret(), t.after_caret()), ("çğ", "ay"));
        t.backspace();
        t.backspace();
        t.backspace(); // nothing left before the caret
        assert_eq!(t.text(), "ay");
        t.delete();
        t.end();
        t.delete(); // nothing after the caret
        t.insert("!");
        assert_eq!(t.text(), "y!");
        t.home();
        t.right();
        assert_eq!(t.before_caret(), "y");
    }
}
