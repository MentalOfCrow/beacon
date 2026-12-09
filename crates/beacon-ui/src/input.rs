//! Single-line text editing state. Drawing is up to the caller.

use unicode_segmentation::UnicodeSegmentation;

/// Text with a caret, plus the IME's uncommitted composition.
///
/// The caret moves and deletes by grapheme cluster, so a letter with its
/// combining marks, a syllable of an Indic script or a combined emoji is
/// one step.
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
        self.text[..self.caret].grapheme_indices(true).next_back().map_or(0, |(i, _)| i)
    }

    fn next(&self) -> usize {
        self.text[self.caret..].graphemes(true).next().map_or(self.caret, |g| self.caret + g.len())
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
    fn a_grapheme_cluster_is_one_step() {
        let mut t = TextInput::default();
        // e + combining acute, a family emoji joined with ZWJ, a Devanagari conjunct, a flag.
        t.insert("e\u{301}\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{915}\u{94D}\u{937}\u{1F1F9}\u{1F1F7}");
        t.backspace();
        assert_eq!(t.text(), "e\u{301}\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{915}\u{94D}\u{937}", "the flag goes as a whole");
        t.left();
        assert_eq!(t.after_caret(), "\u{915}\u{94D}\u{937}");
        t.left();
        assert_eq!(t.before_caret(), "e\u{301}");
        t.delete();
        assert_eq!(t.text(), "e\u{301}\u{915}\u{94D}\u{937}", "the family goes as a whole");
        t.backspace();
        assert_eq!(t.text(), "\u{915}\u{94D}\u{937}", "the letter goes with its accent");
    }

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
