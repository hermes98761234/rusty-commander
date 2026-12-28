use std::time::SystemTime;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub is_link: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub readonly: bool,
    pub hidden: bool,
    pub executable: bool,
    /// Unix permission bits, `None` on platforms without them.
    pub mode: Option<u32>,
}

impl Entry {
    pub fn new(name: impl Into<String>, is_dir: bool, size: u64) -> Self {
        let name = name.into();
        Entry {
            hidden: name.starts_with('.') && name != "..",
            name,
            is_dir,
            is_link: false,
            size,
            modified: None,
            readonly: false,
            executable: false,
            mode: None,
        }
    }

    pub fn parent() -> Self {
        Self::new("..", true, 0)
    }

    pub fn is_parent(&self) -> bool {
        self.name == ".."
    }

    pub fn extension(&self) -> &str {
        match self.name.rfind('.') {
            Some(i) if i > 0 => &self.name[i + 1..],
            _ => "",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SortMode {
    #[default]
    Name,
    Extension,
    Time,
    Size,
    Unsorted,
}

impl SortMode {
    pub const ALL: [SortMode; 5] = [Self::Name, Self::Extension, Self::Time, Self::Size, Self::Unsorted];

    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Extension => "Extension",
            Self::Time => "Time",
            Self::Size => "Size",
            Self::Unsorted => "Unsorted",
        }
    }
}

/// NC order: `..`, then directories, then files. Time and size are descending.
pub fn sort_entries(entries: &mut [Entry], mode: SortMode) {
    entries.sort_by(|a, b| {
        let group = |e: &Entry| (!e.is_parent(), !e.is_dir);
        group(a).cmp(&group(b)).then_with(|| {
            let by_name = || a.name.to_lowercase().cmp(&b.name.to_lowercase());
            match mode {
                SortMode::Unsorted => std::cmp::Ordering::Equal,
                SortMode::Name => by_name(),
                SortMode::Extension => a
                    .extension()
                    .to_lowercase()
                    .cmp(&b.extension().to_lowercase())
                    .then_with(by_name),
                SortMode::Time => b.modified.cmp(&a.modified).then_with(by_name),
                SortMode::Size => b.size.cmp(&a.size).then_with(by_name),
            }
        })
    });
}
