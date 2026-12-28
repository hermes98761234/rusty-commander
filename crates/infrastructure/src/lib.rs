//! Infrastructure layer: the ports implemented on the real OS (Linux, macOS, Windows).

mod archive;
mod config;
mod local_fs;
mod shell;

pub use archive::ZipArchiver;
pub use config::{config_dir, Settings};
pub use local_fs::LocalFs;
pub use shell::{quote, run_shell};

#[cfg(test)]
mod tests;
