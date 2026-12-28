//! Application layer: use cases, written against ports that infrastructure implements.

mod ops;
mod ports;
mod search;

pub use ops::{delete, merge, split, transfer, OpError, Report, Transfer};
pub use ports::{ArchiveItem, Archiver, FileSystem, Observer, Overwrite};
pub use search::{archive_children, dir_size, find_files, subdirectories, FindQuery};
