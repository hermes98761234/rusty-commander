//! Text model behind the built-in editor (F4).

#[derive(Clone)]
struct Snapshot {
    lines: Vec<Vec<char>>,
    row: usize,
    col: usize,
}

pub struct TextBuffer {
    lines: Vec<Vec<char>>,
    pub row: usize,
    pub col: usize,
    pub overwrite: bool,
    pub modified: bool,
    /// Block marks as whole lines: start and end row, inclusive.
    pub block: (Option<usize>, Option<usize>),
    crlf: bool,
    undo: Vec<Snapshot>,
}

const UNDO_LIMIT: usize = 200;

impl TextBuffer {
    /// Line endings are detected here and restored by `contents`.
    pub fn new(text: &str) -> Self {
        let crlf = text.contains("\r\n");
        let lines = text
            .split('\n')
            .map(|l| if crlf { l.strip_suffix('\r').unwrap_or(l) } else { l })
            .map(|l| l.chars().collect())
            .collect();
        TextBuffer {
            lines,
            row: 0,
            col: 0,
            overwrite: false,
            modified: false,
            block: (None, None),
            crlf,
            undo: Vec::new(),
        }
    }

    pub fn contents(&self) -> String {
        let eol = if self.crlf { "\r\n" } else { "\n" };
        self.lines
            .iter()
            .map(|l| l.iter().collect::<String>())
            .collect::<Vec<_>>()
            .join(eol)
    }

    pub fn lines(&self) -> &[Vec<char>] {
        &self.lines
    }

    fn checkpoint(&mut self) {
        if self.undo.len() == UNDO_LIMIT {
            self.undo.remove(0);
        }
        // ponytail: whole-buffer snapshots; switch to edit deltas if large files feel slow.
        self.undo.push(Snapshot {
            lines: self.lines.clone(),
            row: self.row,
            col: self.col,
        });
        self.modified = true;
    }

    pub fn undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            (self.lines, self.row, self.col) = (s.lines, s.row, s.col);
            self.block = (None, None);
        }
    }

    pub fn move_to(&mut self, row: usize, col: usize) {
        self.row = row.min(self.lines.len() - 1);
        self.col = col.min(self.lines[self.row].len());
    }

    pub fn left(&mut self) {
        if self.col > 0 {
            self.col -= 1;
        } else if self.row > 0 {
            self.move_to(self.row - 1, usize::MAX);
        }
    }

    pub fn right(&mut self) {
        if self.col < self.lines[self.row].len() {
            self.col += 1;
        } else if self.row + 1 < self.lines.len() {
            self.move_to(self.row + 1, 0);
        }
    }

    pub fn insert(&mut self, c: char) {
        self.checkpoint();
        let line = &mut self.lines[self.row];
        if self.overwrite && self.col < line.len() {
            line[self.col] = c;
        } else {
            line.insert(self.col, c);
        }
        self.col += 1;
    }

    pub fn newline(&mut self) {
        self.checkpoint();
        let tail = self.lines[self.row].split_off(self.col);
        self.lines.insert(self.row + 1, tail);
        self.row += 1;
        self.col = 0;
        self.block = (None, None);
    }

    pub fn delete(&mut self) {
        if self.col < self.lines[self.row].len() {
            self.checkpoint();
            self.lines[self.row].remove(self.col);
        } else if self.row + 1 < self.lines.len() {
            self.checkpoint();
            let next = self.lines.remove(self.row + 1);
            self.lines[self.row].extend(next);
            self.block = (None, None);
        }
    }

    pub fn backspace(&mut self) {
        if self.row > 0 || self.col > 0 {
            self.left();
            self.delete();
        }
    }

    /// Ctrl+Y.
    pub fn delete_line(&mut self) {
        self.checkpoint();
        if self.lines.len() > 1 {
            self.lines.remove(self.row);
        } else {
            self.lines[0].clear();
        }
        self.move_to(self.row, 0);
        self.block = (None, None);
    }

    pub fn block_range(&self) -> Option<(usize, usize)> {
        match self.block {
            (Some(a), Some(b)) => Some((a.min(b), a.max(b).min(self.lines.len() - 1))),
            _ => None,
        }
    }

    /// F5: inserts a copy of the block above the cursor line.
    pub fn copy_block(&mut self) {
        if let Some((a, b)) = self.block_range() {
            self.checkpoint();
            let copy = self.lines[a..=b].to_vec();
            self.lines.splice(self.row..self.row, copy);
            self.block = (None, None);
        }
    }

    /// F6: moves the block above the cursor line.
    pub fn move_block(&mut self) {
        if let Some((a, b)) = self.block_range() {
            if (a..=b).contains(&self.row) {
                return;
            }
            self.checkpoint();
            let cut: Vec<_> = self.lines.drain(a..=b).collect();
            if self.row > b {
                self.row -= cut.len();
            }
            self.lines.splice(self.row..self.row, cut);
            self.col = 0;
            self.block = (None, None);
        }
    }

    /// F8.
    pub fn delete_block(&mut self) {
        if let Some((a, b)) = self.block_range() {
            self.checkpoint();
            self.lines.drain(a..=b);
            if self.lines.is_empty() {
                self.lines.push(Vec::new());
            }
            self.move_to(a, 0);
            self.block = (None, None);
        }
    }

    // Position of the next case-insensitive match at or after (row, col).
    fn locate(&self, needle: &[char], row: usize, col: usize) -> Option<(usize, usize)> {
        let lower = |c: &char| c.to_lowercase().next().unwrap_or(*c);
        let needle: Vec<char> = needle.iter().map(lower).collect();
        (row..self.lines.len()).find_map(|r| {
            let line: Vec<char> = self.lines[r].iter().map(lower).collect();
            let from = if r == row { col } else { 0 };
            (from..=line.len().checked_sub(needle.len())?)
                .find(|&c| line[c..c + needle.len()] == needle[..])
                .map(|c| (r, c))
        })
    }

    /// Moves to the next match, leaving the cursor after it.
    pub fn find(&mut self, needle: &str) -> bool {
        let needle: Vec<char> = needle.chars().collect();
        if needle.is_empty() {
            return false;
        }
        match self.locate(&needle, self.row, self.col) {
            Some((r, c)) => {
                (self.row, self.col) = (r, c + needle.len());
                true
            }
            None => false,
        }
    }

    /// Replaces every match from the start of the file; returns how many.
    pub fn replace_all(&mut self, from: &str, to: &str) -> usize {
        let from: Vec<char> = from.chars().collect();
        if from.is_empty() || self.locate(&from, 0, 0).is_none() {
            return 0;
        }
        self.checkpoint();
        let to: Vec<char> = to.chars().collect();
        let (mut row, mut col, mut n) = (0, 0, 0);
        while let Some((r, c)) = self.locate(&from, row, col) {
            self.lines[r].splice(c..c + from.len(), to.iter().copied());
            (row, col) = (r, c + to.len());
            n += 1;
        }
        self.move_to(self.row, self.col);
        n
    }
}
