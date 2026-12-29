//! State of the full-screen viewer and editor, and of the directory tree.

use std::path::{Path, PathBuf};

use rc_application::{subdirectories, FileSystem};
use rc_domain::{table_lines, ArchiveLocation, Preview, TextBuffer};
use rc_infrastructure::TempDir;

/// Makes file bytes safe to draw: tabs expanded, control characters dotted.
pub fn printable(line: &str) -> String {
    let mut out = String::new();
    for c in line.chars() {
        match c {
            '\t' => out.extend(std::iter::repeat_n(' ', 8 - out.chars().count() % 8)),
            '\r' => {}
            c if c.is_control() => out.push('·'),
            c => out.push(c),
        }
    }
    out
}

pub struct Viewer {
    pub title: String,
    data: Vec<u8>,
    pub truncated: bool,
    pub hex: bool,
    pub wrap: bool,
    pub top: usize,
    pub left: usize,
    pub needle: String,
    /// A decoded database, spreadsheet, document or picture.
    pub preview: Option<Preview>,
    /// F8: show the preview rather than the raw bytes.
    pub formatted: bool,
    rows: Vec<String>,
    laid_out: Option<(usize, bool, bool, bool)>,
}

impl Viewer {
    pub fn new(title: String, data: Vec<u8>, truncated: bool) -> Self {
        let hex = data.iter().take(4096).any(|&b| b == 0);
        Viewer {
            title,
            data,
            truncated,
            hex,
            wrap: true,
            top: 0,
            left: 0,
            needle: String::new(),
            preview: None,
            formatted: false,
            rows: Vec::new(),
            laid_out: None,
        }
    }

    pub fn set_preview(&mut self, preview: Preview) {
        self.preview = Some(preview);
        self.formatted = true;
        self.hex = false;
        self.laid_out = None;
    }

    pub fn picture(&self) -> Option<(u32, u32, &[[u8; 3]])> {
        match &self.preview {
            Some(Preview::Image { width, height, pixels }) if self.formatted => Some((*width, *height, pixels)),
            _ => None,
        }
    }

    /// Display rows for a screen of `width` columns, rebuilt only when the mode changes.
    pub fn rows(&mut self, width: usize) -> &[String] {
        let key = (width.max(1), self.wrap, self.hex, self.formatted);
        if self.laid_out != Some(key) {
            self.laid_out = Some(key);
            let preview = self.preview.as_ref().filter(|_| self.formatted);
            self.rows = if let Some(Preview::Table(rows)) = preview {
                table_lines(rows)
            } else if let Some(Preview::Image { .. }) = preview {
                Vec::new()
            } else if self.hex && preview.is_none() {
                self.data
                    .chunks(16)
                    .enumerate()
                    .map(|(i, c)| hex_row(i * 16, c))
                    .collect()
            } else {
                let text = match preview {
                    Some(Preview::Text(t)) => t.as_str().into(),
                    _ => String::from_utf8_lossy(&self.data),
                };
                let lines = text.split('\n').map(printable);
                if self.wrap {
                    lines.flat_map(|l| wrap(&l, key.0)).collect()
                } else {
                    lines.collect()
                }
            };
        }
        &self.rows
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// F7 / Shift+F7: the next row containing the needle, below the top one.
    pub fn search(&mut self, from_next: bool) -> bool {
        let needle = self.needle.to_lowercase();
        let start = self.top + usize::from(from_next);
        match self
            .rows
            .iter()
            .skip(start)
            .position(|r| r.to_lowercase().contains(&needle))
        {
            Some(i) => {
                self.top = start + i;
                true
            }
            None => false,
        }
    }
}

fn wrap(line: &str, width: usize) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return vec![String::new()];
    }
    chars.chunks(width).map(|c| c.iter().collect()).collect()
}

fn hex_row(offset: usize, bytes: &[u8]) -> String {
    let hex: String = (0..16)
        .map(|i| {
            let gap = if i == 8 { " " } else { "" };
            bytes.get(i).map_or(format!("{gap}   "), |b| format!("{gap}{b:02X} "))
        })
        .collect();
    let ascii: String = bytes
        .iter()
        .map(|&b| if (32..127).contains(&b) { b as char } else { '.' })
        .collect();
    format!("{offset:08X}  {hex} {ascii}")
}

pub struct Editor {
    pub path: PathBuf,
    pub buffer: TextBuffer,
    pub top: usize,
    pub left: usize,
    pub needle: String,
    /// Set when the file came out of an archive: saving puts it back.
    pub back: Option<(ArchiveLocation, TempDir)>,
    /// Text rows visible at the last render, for PgUp/PgDn.
    pub height: usize,
}

pub struct Node {
    pub path: PathBuf,
    pub depth: usize,
    pub open: bool,
}

pub struct Tree {
    pub nodes: Vec<Node>,
    pub cursor: usize,
}

impl Tree {
    /// A tree from the root of `path`, opened down to it.
    pub fn new(fs: &dyn FileSystem, path: &Path) -> Tree {
        let mut chain: Vec<&Path> = path.ancestors().collect();
        chain.reverse();
        let mut tree = Tree {
            nodes: vec![Node {
                path: chain[0].into(),
                depth: 0,
                open: false,
            }],
            cursor: 0,
        };
        for p in chain {
            if let Some(i) = tree.nodes.iter().position(|n| n.path == p) {
                tree.cursor = i;
                tree.open(fs, i);
            }
        }
        tree
    }

    pub fn current(&self) -> &Path {
        &self.nodes[self.cursor].path
    }

    pub fn move_cursor(&mut self, delta: isize) {
        self.cursor = self.cursor.saturating_add_signed(delta).min(self.nodes.len() - 1);
    }

    pub fn open(&mut self, fs: &dyn FileSystem, i: usize) {
        if self.nodes[i].open {
            return;
        }
        self.nodes[i].open = true;
        let depth = self.nodes[i].depth + 1;
        let children = subdirectories(fs, &self.nodes[i].path).into_iter().map(|path| Node {
            path,
            depth,
            open: false,
        });
        self.nodes.splice(i + 1..i + 1, children);
    }

    /// Closes the node under the cursor, or steps to its parent.
    pub fn close(&mut self) {
        let depth = self.nodes[self.cursor].depth;
        if self.nodes[self.cursor].open {
            self.nodes[self.cursor].open = false;
            let end = self.nodes[self.cursor + 1..]
                .iter()
                .position(|n| n.depth <= depth)
                .map_or(self.nodes.len(), |i| self.cursor + 1 + i);
            self.nodes.drain(self.cursor + 1..end);
        } else if let Some(i) = self.nodes[..self.cursor].iter().rposition(|n| n.depth < depth) {
            self.cursor = i;
        }
    }
}
