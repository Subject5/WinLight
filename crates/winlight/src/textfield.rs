//! Campo de texto de una línea (la lógica, sin dibujo): cursor, borrar por palabra, seleccionar todo.

#[derive(Default, Debug)]
pub struct TextField {
    text: String,
    /// Posición del cursor en bytes (siempre en un límite de carácter).
    caret: usize,
    all_selected: bool,
}

impl TextField {
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Posición del cursor en unidades UTF-16 (lo que usa DirectWrite).
    pub fn caret_utf16(&self) -> u32 {
        self.text[..self.caret].encode_utf16().count() as u32
    }

    pub fn is_all_selected(&self) -> bool {
        self.all_selected && !self.text.is_empty()
    }

    pub fn select_all(&mut self) {
        self.all_selected = true;
        self.caret = self.text.len();
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.caret = 0;
        self.all_selected = false;
    }

    /// Escribe `s` en el cursor (reemplaza todo si estaba seleccionado). Ignora caracteres de control.
    pub fn insert(&mut self, s: &str) {
        let clean: String = s.chars().filter(|c| !c.is_control()).collect();
        if clean.is_empty() {
            return;
        }
        if self.all_selected {
            self.clear();
        }
        self.text.insert_str(self.caret, &clean);
        self.caret += clean.len();
    }

    fn take_selection(&mut self) -> bool {
        if self.is_all_selected() {
            self.clear();
            return true;
        }
        self.all_selected = false;
        false
    }

    pub fn backspace(&mut self, word: bool) {
        if self.take_selection() {
            return;
        }
        let start = if word { self.word_left() } else { self.prev_char() };
        self.text.replace_range(start..self.caret, "");
        self.caret = start;
    }

    pub fn delete(&mut self, word: bool) {
        if self.take_selection() {
            return;
        }
        let end = if word { self.word_right() } else { self.next_char() };
        self.text.replace_range(self.caret..end, "");
    }

    pub fn left(&mut self, word: bool) {
        if std::mem::take(&mut self.all_selected) {
            self.caret = 0;
            return;
        }
        self.caret = if word { self.word_left() } else { self.prev_char() };
    }

    pub fn right(&mut self, word: bool) {
        if std::mem::take(&mut self.all_selected) {
            self.caret = self.text.len();
            return;
        }
        self.caret = if word { self.word_right() } else { self.next_char() };
    }

    pub fn home(&mut self) {
        self.all_selected = false;
        self.caret = 0;
    }

    pub fn end(&mut self) {
        self.all_selected = false;
        self.caret = self.text.len();
    }

    fn prev_char(&self) -> usize {
        self.text[..self.caret].char_indices().next_back().map_or(0, |(i, _)| i)
    }

    fn next_char(&self) -> usize {
        self.text[self.caret..].chars().next().map_or(self.caret, |c| self.caret + c.len_utf8())
    }

    /// Inicio de la palabra a la izquierda (salta primero los espacios).
    fn word_left(&self) -> usize {
        let before = &self.text[..self.caret];
        let trimmed = before.trim_end();
        trimmed.rfind(char::is_whitespace).map_or(0, |i| i + trimmed[i..].chars().next().unwrap().len_utf8())
    }

    /// Fin de la palabra a la derecha (salta primero los espacios).
    fn word_right(&self) -> usize {
        let after = &self.text[self.caret..];
        let skip = after.len() - after.trim_start().len();
        let rest = &after[skip..];
        self.caret + skip + rest.find(char::is_whitespace).unwrap_or(rest.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(s: &str) -> TextField {
        let mut f = TextField::default();
        f.insert(s);
        f
    }

    #[test]
    fn typing_and_backspace() {
        let mut f = field("hola");
        f.backspace(false);
        assert_eq!(f.text(), "hol");
        f.insert("á");
        assert_eq!(f.text(), "holá");
        assert_eq!(f.caret_utf16(), 4);
        f.backspace(false);
        assert_eq!(f.text(), "hol");
    }

    #[test]
    fn word_deletion() {
        let mut f = field("visual studio code");
        f.backspace(true);
        assert_eq!(f.text(), "visual studio ");
        f.backspace(true);
        assert_eq!(f.text(), "visual ");
        f.home();
        f.delete(true);
        assert_eq!(f.text(), " ");
    }

    #[test]
    fn select_all_is_replaced_by_typing() {
        let mut f = field("notepad");
        f.select_all();
        f.insert("c");
        assert_eq!(f.text(), "c");
        f.select_all();
        f.backspace(false);
        assert_eq!(f.text(), "");
    }

    #[test]
    fn cursor_moves_by_char_and_word() {
        let mut f = field("ab cd");
        f.left(true);
        assert_eq!(f.caret_utf16(), 3);
        f.left(false);
        assert_eq!(f.caret_utf16(), 2);
        f.right(true);
        assert_eq!(f.caret_utf16(), 5);
        f.insert("!");
        assert_eq!(f.text(), "ab cd!");
    }

    #[test]
    fn control_characters_are_ignored() {
        let f = field("a\u{8}\tb");
        assert_eq!(f.text(), "ab");
    }

    #[test]
    fn emoji_is_one_step() {
        let mut f = field("a😀");
        assert_eq!(f.caret_utf16(), 3);
        f.left(false);
        assert_eq!(f.caret_utf16(), 1);
        f.delete(false);
        assert_eq!(f.text(), "a");
    }
}
