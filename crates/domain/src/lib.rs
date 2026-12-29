//! Domain layer: the commander's rules and data. No I/O, no UI.

mod command_line;
mod compare;
mod editor;
mod entry;
mod mask;
mod panel;
mod preview;
mod user_files;

pub use command_line::CommandLine;
pub use compare::differing;
pub use editor::TextBuffer;
pub use entry::{sort_entries, Entry, SortMode};
pub use mask::matches_mask;
pub use panel::{ArchiveLocation, Panel, ViewMode};
pub use preview::{table_lines, Preview};
pub use user_files::{association_for, expand_placeholders, parse_menu, MenuItem};

#[cfg(test)]
mod tests;
