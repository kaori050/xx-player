//! Однострочное текстовое поле. Пока поле активно, горячие клавиши не перехватывают ввод.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Debug, Clone, Default)]
pub struct TextInput {
    pub text: String,
    /// Позиция курсора в символах.
    pub cursor: usize,
}

pub enum InputResult {
    Changed,
    Unchanged,
    Submit,
    Cancel,
    /// Клавиша не относится к полю (стрелки вверх/вниз, Tab…).
    Other(KeyEvent),
}

impl TextInput {
    pub fn new(text: &str) -> Self {
        Self {
            text: text.to_string(),
            cursor: text.chars().count(),
        }
    }

    fn byte_idx(&self, ch: usize) -> usize {
        self.text
            .char_indices()
            .nth(ch)
            .map(|(i, _)| i)
            .unwrap_or(self.text.len())
    }

    pub fn set(&mut self, s: &str) {
        self.text = s.to_string();
        self.cursor = s.chars().count();
    }

    pub fn handle(&mut self, k: KeyEvent) -> InputResult {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Esc => InputResult::Cancel,
            KeyCode::Enter => InputResult::Submit,
            KeyCode::Char('u') if ctrl => {
                self.text.clear();
                self.cursor = 0;
                InputResult::Changed
            }
            KeyCode::Char('w') if ctrl => {
                let chars: Vec<char> = self.text.chars().collect();
                let mut i = self.cursor;
                while i > 0 && chars[i - 1] == ' ' {
                    i -= 1;
                }
                while i > 0 && chars[i - 1] != ' ' && chars[i - 1] != '/' {
                    i -= 1;
                }
                let (a, b) = (self.byte_idx(i), self.byte_idx(self.cursor));
                self.text.replace_range(a..b, "");
                self.cursor = i;
                InputResult::Changed
            }
            KeyCode::Char(c) if !ctrl => {
                let i = self.byte_idx(self.cursor);
                self.text.insert(i, c);
                self.cursor += 1;
                InputResult::Changed
            }
            KeyCode::Backspace => {
                if self.cursor > 0 {
                    let a = self.byte_idx(self.cursor - 1);
                    let b = self.byte_idx(self.cursor);
                    self.text.replace_range(a..b, "");
                    self.cursor -= 1;
                    InputResult::Changed
                } else {
                    InputResult::Unchanged
                }
            }
            KeyCode::Delete => {
                if self.cursor < self.text.chars().count() {
                    let a = self.byte_idx(self.cursor);
                    let b = self.byte_idx(self.cursor + 1);
                    self.text.replace_range(a..b, "");
                    InputResult::Changed
                } else {
                    InputResult::Unchanged
                }
            }
            KeyCode::Left => {
                self.cursor = self.cursor.saturating_sub(1);
                InputResult::Unchanged
            }
            KeyCode::Right => {
                self.cursor = (self.cursor + 1).min(self.text.chars().count());
                InputResult::Unchanged
            }
            KeyCode::Home => {
                self.cursor = 0;
                InputResult::Unchanged
            }
            KeyCode::End => {
                self.cursor = self.text.chars().count();
                InputResult::Unchanged
            }
            _ => InputResult::Other(k),
        }
    }

    /// Автодополнение пути к каталогу по Tab.
    pub fn complete_dir(&mut self) {
        let text = crate::app::expand_tilde(&self.text);
        let path = std::path::Path::new(&text);
        let (dir, prefix) = if text.ends_with(std::path::MAIN_SEPARATOR) || text.ends_with('/') {
            (path.to_path_buf(), String::new())
        } else {
            (
                path.parent().map(|p| p.to_path_buf()).unwrap_or_default(),
                path.file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            )
        };
        let Ok(rd) = std::fs::read_dir(if dir.as_os_str().is_empty() {
            std::path::Path::new(".")
        } else {
            &dir
        }) else {
            return;
        };
        let mut matches: Vec<String> = rd
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(&prefix) && !n.starts_with('.'))
            .collect();
        matches.sort();
        if matches.is_empty() {
            return;
        }
        let mut common: Vec<char> = matches[0].chars().collect();
        for m in &matches[1..] {
            let mc: Vec<char> = m.chars().collect();
            let n = common.iter().zip(&mc).take_while(|(a, b)| a == b).count();
            common.truncate(n);
        }
        let mut full = dir.join(common.iter().collect::<String>());
        if matches.len() == 1 {
            full.push("");
        }
        self.set(&full.to_string_lossy());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }

    #[test]
    fn hotkey_letters_are_plain_text() {
        let mut t = TextInput::default();
        for c in "q /sпривет".chars() {
            assert!(matches!(t.handle(key(KeyCode::Char(c))), InputResult::Changed));
        }
        assert_eq!(t.text, "q /sпривет");
        t.handle(key(KeyCode::Left));
        t.handle(key(KeyCode::Backspace));
        assert_eq!(t.text, "q /sпривт");
        assert!(matches!(t.handle(key(KeyCode::Esc)), InputResult::Cancel));
    }
}
