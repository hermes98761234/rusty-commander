use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::{matches_mask, sort_entries, Entry, SortMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ViewMode {
    Brief,
    #[default]
    Full,
    Info,
    Tree,
    QuickView,
}

impl ViewMode {
    pub const ALL: [ViewMode; 5] = [Self::Brief, Self::Full, Self::Info, Self::Tree, Self::QuickView];

    pub fn label(self) -> &'static str {
        match self {
            Self::Brief => "Brief",
            Self::Full => "Full",
            Self::Info => "Info",
            Self::Tree => "Tree",
            Self::QuickView => "Quick view",
        }
    }
}

/// A position inside an archive that is being browsed like a directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveLocation {
    pub file: PathBuf,
    /// `""` for the archive root, otherwise `dir/sub` with `/` separators.
    pub inner: String,
}

#[derive(Clone, Debug, Default)]
pub struct Panel {
    pub path: PathBuf,
    pub archive: Option<ArchiveLocation>,
    entries: Vec<Entry>,
    pub cursor: usize,
    selected: BTreeSet<String>,
    pub sort: SortMode,
    pub view: ViewMode,
    pub show_hidden: bool,
    /// Only files matching this mask are listed; directories always are.
    pub filter: String,
}

impl Panel {
    pub fn new(path: PathBuf) -> Self {
        Panel {
            path,
            show_hidden: true,
            ..Default::default()
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Replaces the listing, keeping cursor and selection attached to names.
    pub fn set_entries(&mut self, mut entries: Vec<Entry>) {
        let current = self.current().map(|e| e.name.clone());
        entries.retain(|e| {
            e.is_parent()
                || ((self.show_hidden || !e.hidden)
                    && (e.is_dir || self.filter.is_empty() || matches_mask(&self.filter, &e.name)))
        });
        sort_entries(&mut entries, self.sort);
        self.entries = entries;
        self.selected.retain(|n| self.entries.iter().any(|e| &e.name == n));
        match current.and_then(|n| self.entries.iter().position(|e| e.name == n)) {
            Some(i) => self.cursor = i,
            None => self.cursor = self.cursor.min(self.entries.len().saturating_sub(1)),
        }
    }

    pub fn current(&self) -> Option<&Entry> {
        self.entries.get(self.cursor)
    }

    pub fn move_cursor(&mut self, delta: isize) {
        let last = self.entries.len().saturating_sub(1);
        self.cursor = self.cursor.saturating_add_signed(delta).min(last);
    }

    pub fn focus(&mut self, name: &str) -> bool {
        match self.entries.iter().position(|e| e.name == name) {
            Some(i) => {
                self.cursor = i;
                true
            }
            None => false,
        }
    }

    pub fn is_selected(&self, name: &str) -> bool {
        self.selected.contains(name)
    }

    pub fn toggle_current(&mut self) {
        if let Some(e) = self.entries.get(self.cursor).filter(|e| !e.is_parent()) {
            if !self.selected.remove(&e.name) {
                self.selected.insert(e.name.clone());
            }
        }
    }

    /// Gray `+` / `-`: selects or unselects files by mask.
    pub fn select_mask(&mut self, mask: &str, select: bool) {
        for e in self.entries.iter().filter(|e| !e.is_dir && matches_mask(mask, &e.name)) {
            if select {
                self.selected.insert(e.name.clone());
            } else {
                self.selected.remove(&e.name);
            }
        }
    }

    /// Gray `*`: inverts the selection of files.
    pub fn invert_selection(&mut self) {
        for e in self.entries.iter().filter(|e| !e.is_dir) {
            if !self.selected.remove(&e.name) {
                self.selected.insert(e.name.clone());
            }
        }
    }

    pub fn set_selection(&mut self, names: impl IntoIterator<Item = String>) {
        self.selected = names.into_iter().collect();
    }

    pub fn clear_selection(&mut self) {
        self.selected.clear();
    }

    /// What a file operation acts on: the selection, else the entry under the cursor.
    pub fn targets(&self) -> Vec<Entry> {
        if self.selected.is_empty() {
            self.current().filter(|e| !e.is_parent()).cloned().into_iter().collect()
        } else {
            self.entries
                .iter()
                .filter(|e| self.selected.contains(&e.name))
                .cloned()
                .collect()
        }
    }

    /// (selected count, selected bytes)
    pub fn selection_stats(&self) -> (usize, u64) {
        self.entries
            .iter()
            .filter(|e| self.selected.contains(&e.name))
            .fold((0, 0), |(n, s), e| (n + 1, s + e.size))
    }

    /// Records a computed directory size so it shows in the listing.
    pub fn set_dir_size(&mut self, name: &str, size: u64) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.name == name) {
            e.size = size;
        }
    }

    /// Alt+letters quick search: jumps to the first name with this prefix.
    pub fn quick_search(&mut self, prefix: &str) -> bool {
        let prefix = prefix.to_lowercase();
        match self
            .entries
            .iter()
            .position(|e| e.name.to_lowercase().starts_with(&prefix))
        {
            Some(i) => {
                self.cursor = i;
                true
            }
            None => false,
        }
    }
}
