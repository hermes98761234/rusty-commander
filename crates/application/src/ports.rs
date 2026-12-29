use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rc_domain::{Entry, Preview};

pub trait FileSystem {
    /// Entries of a directory, without `..`.
    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>>;
    /// Metadata without following symlinks; `None` if the path does not exist.
    fn stat(&self, path: &Path) -> Option<Entry>;
    fn is_dir(&self, path: &Path) -> bool;
    /// True when both paths name the same file on disk.
    fn same(&self, a: &Path, b: &Path) -> bool;
    fn create_dir(&self, path: &Path) -> io::Result<()>;
    /// Copies contents and permissions, replacing `to` only once the copy is complete.
    /// `progress` gets bytes copied so far; returning false cancels (`Ok(false)`).
    fn copy_file(&self, from: &Path, to: &Path, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<bool>;
    fn copy_link(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Removes a file or a symlink (never the link's target).
    fn remove_file(&self, path: &Path) -> io::Result<()>;
    /// Removes an empty directory.
    fn remove_dir(&self, path: &Path) -> io::Result<()>;
    fn open(&self, path: &Path) -> io::Result<Box<dyn Read>>;
    fn create_new(&self, path: &Path) -> io::Result<Box<dyn Write>>;
    /// Reads at most `limit` bytes; the flag says whether the file was longer.
    fn read(&self, path: &Path, limit: usize) -> io::Result<(Vec<u8>, bool)>;
    fn write(&self, path: &Path, data: &[u8]) -> io::Result<()>;
    fn set_attributes(
        &self,
        path: &Path,
        readonly: bool,
        mode: Option<u32>,
        modified: Option<SystemTime>,
    ) -> io::Result<()>;
    fn volumes(&self) -> Vec<PathBuf>;
    /// (free, total) bytes of the volume holding `path`.
    fn space(&self, path: &Path) -> Option<(u64, u64)>;
}

#[derive(Clone, Debug)]
pub struct ArchiveItem {
    /// `/`-separated, no leading or trailing slash.
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

pub trait Archiver {
    /// Whether a file name looks like an archive that can be browsed.
    fn handles(&self, name: &str) -> bool;
    /// Whether entries can be added to and deleted from it.
    fn writable(&self, name: &str) -> bool;
    /// Deletes entries (and, for directories, everything below them).
    fn remove(&self, archive: &Path, paths: &[String], observer: &mut dyn Observer) -> io::Result<()>;
    /// Adds or replaces `names` found under `base`, placing them in `inner`.
    fn add(
        &self,
        archive: &Path,
        inner: &str,
        base: &Path,
        names: &[String],
        observer: &mut dyn Observer,
    ) -> io::Result<usize>;
    fn list(&self, archive: &Path) -> io::Result<Vec<ArchiveItem>>;
    /// Extracts `names` (children of `inner`) into `dest`, asking before overwriting.
    fn extract(
        &self,
        archive: &Path,
        inner: &str,
        names: &[String],
        dest: &Path,
        observer: &mut dyn Observer,
    ) -> io::Result<usize>;
    /// Creates a new archive from `names` under `base`.
    fn pack(
        &self,
        archive: &Path,
        base: &Path,
        names: &[String],
        observer: &mut dyn Observer,
    ) -> io::Result<usize>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overwrite {
    Yes,
    No,
    All,
    SkipAll,
    Cancel,
}

/// How a long operation talks back to the user.
pub trait Observer {
    /// Called before and during work on `path`; false cancels.
    fn progress(&mut self, path: &Path, done: u64, total: u64) -> bool;
    fn conflict(&mut self, path: &Path) -> Overwrite;
    /// Asked when an archive is encrypted; `None` gives up.
    fn password(&mut self, _archive: &Path) -> Option<String> {
        None
    }
}

/// Commander Link: a second machine whose files appear under `root`.
pub trait Link {
    fn root(&self) -> PathBuf;
    /// The connected host, if any.
    fn host(&self) -> Option<String>;
    fn connect(&self, host: &str) -> io::Result<()>;
    fn disconnect(&self);
}

/// A two-way byte stream, such as a serial line.
pub trait Stream: std::io::Read + std::io::Write {}

impl<T: std::io::Read + std::io::Write + ?Sized> Stream for T {}

/// The file viewers for formats that are not plain text.
pub trait Previewer {
    /// `None` when the format is not recognised.
    fn preview(&self, name: &str, data: &[u8]) -> Option<Result<Preview, String>>;
}

/// A removable disk or a partition on one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disk {
    /// `/dev/sdb`, `/dev/disk4` or `E:`.
    pub device: String,
    pub size: u64,
    pub model: String,
    pub filesystem: String,
    pub mounted: bool,
    pub whole: bool,
}

/// The Disk menu. `disks` returns removable media only.
pub trait DiskTool {
    fn disks(&self) -> io::Result<Vec<Disk>>;
    fn format(&self, disk: &Disk, label: &str) -> io::Result<()>;
    fn label(&self, disk: &Disk, label: &str) -> io::Result<()>;
    /// Sector-for-sector copy. `Unsupported` where only files can be copied.
    fn copy(&self, from: &Disk, to: &Disk, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<()>;
}
