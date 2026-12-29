//! Infrastructure layer: the ports implemented on the real OS (Linux, macOS, Windows).

mod archive;
mod config;
mod disk;
mod link;
mod local_fs;
mod mail;
mod preview;
mod print;
mod serial;
mod shell;

pub use archive::tempdir::TempDir;
pub use archive::Archives;
pub use config::{config_dir, Settings};
pub use disk::SystemDisks;
pub use link::{serve, RoutedFs};
pub use local_fs::LocalFs;
pub use mail::mail;
pub use preview::Viewers;
pub use print::print;
pub use serial::open_serial;
pub use shell::{quote, run_shell};

#[cfg(test)]
mod tests;
