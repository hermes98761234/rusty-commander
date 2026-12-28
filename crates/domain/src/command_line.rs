/// The DOS-like command line under the panels, with its history.
#[derive(Clone, Debug, Default)]
pub struct CommandLine {
    text: Vec<char>,
    cursor: usize,
    history: Vec<String>,
    recall: Option<usize>,
}

const HISTORY_LIMIT: usize = 100;

impl CommandLine {
    pub fn text(&self) -> String {
        self.text.iter().collect()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn history(&self) -> &[String] {
        &self.history
    }

    pub fn set(&mut self, s: &str) {
        self.text = s.chars().collect();
        self.cursor = self.text.len();
    }

    pub fn insert(&mut self, s: &str) {
        for c in s.chars() {
            self.text.insert(self.cursor, c);
            self.cursor += 1;
        }
    }

    pub fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            self.text.remove(self.cursor);
        }
    }

    pub fn delete(&mut self) {
        if self.cursor < self.text.len() {
            self.text.remove(self.cursor);
        }
    }

    pub fn move_cursor(&mut self, delta: isize) {
        self.cursor = self.cursor.saturating_add_signed(delta).min(self.text.len());
    }

    pub fn clear(&mut self) {
        self.set("");
        self.recall = None;
    }

    /// Takes the line for execution and remembers it.
    pub fn submit(&mut self) -> String {
        let s = self.text();
        self.remember(&s);
        self.clear();
        s
    }

    pub fn remember(&mut self, s: &str) {
        if !s.trim().is_empty() {
            self.history.retain(|h| h != s);
            self.history.push(s.to_string());
            if self.history.len() > HISTORY_LIMIT {
                self.history.remove(0);
            }
        }
    }

    /// Ctrl+E (older, `-1`) and Ctrl+X (newer, `+1`).
    pub fn recall(&mut self, delta: isize) {
        if self.history.is_empty() {
            return;
        }
        let end = self.history.len();
        let i = self.recall.unwrap_or(end).saturating_add_signed(delta).min(end);
        let s = self.history.get(i).cloned().unwrap_or_default();
        self.set(&s);
        self.recall = Some(i);
    }
}
