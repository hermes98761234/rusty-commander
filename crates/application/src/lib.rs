//! Application layer: use cases, written against ports that infrastructure implements.

mod ops;
mod ports;
mod search;
mod sync;
mod xmodem;

pub use ops::{delete, merge, split, transfer, OpError, Report, Transfer};
pub use ports::{ArchiveItem, Archiver, Disk, DiskTool, FileSystem, Link, Observer, Overwrite, Previewer, Stream};
pub use search::{archive_children, dir_size, find_files, subdirectories, FindQuery};
pub use sync::{largest_files, sync_plan};
pub use xmodem::{xmodem_receive, xmodem_send};
