use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use rc_application::{ArchiveItem, Archiver, Observer, Overwrite};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::local_fs::{part_path, replace};

pub struct ZipArchiver;

fn open(archive: &Path) -> io::Result<ZipArchive<File>> {
    Ok(ZipArchive::new(File::open(archive)?)?)
}

fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "Cancelled")
}

impl Archiver for ZipArchiver {
    fn list(&self, archive: &Path) -> io::Result<Vec<ArchiveItem>> {
        let mut zip = open(archive)?;
        let mut out = Vec::new();
        for i in 0..zip.len() {
            let f = zip.by_index_raw(i)?;
            // `enclosed_name` rejects `..` and absolute paths (zip slip).
            let Some(path) = f.enclosed_name() else { continue };
            let path: Vec<_> = path.iter().map(|c| c.to_string_lossy()).collect();
            out.push(ArchiveItem {
                path: path.join("/"),
                is_dir: f.is_dir(),
                size: f.size(),
                modified: None,
            });
        }
        Ok(out)
    }

    fn extract(
        &self,
        archive: &Path,
        inner: &str,
        names: &[String],
        dest: &Path,
        obs: &mut dyn Observer,
    ) -> io::Result<usize> {
        let mut zip = open(archive)?;
        let (mut count, mut always) = (0, None);
        for i in 0..zip.len() {
            let mut f = zip.by_index(i)?;
            let Some(path) = f.enclosed_name() else { continue };
            let Ok(rel) = path.strip_prefix(inner) else { continue };
            let wanted = rel
                .iter()
                .next()
                .is_some_and(|first| names.iter().any(|n| first == n.as_str()));
            if !wanted {
                continue;
            }
            let target = dest.join(rel);
            // Refuse to write through a symlink that already sits in the destination.
            let through_link = target
                .ancestors()
                .take_while(|a| *a != dest)
                .any(|a| fs::symlink_metadata(a).is_ok_and(|m| m.file_type().is_symlink()));
            if through_link {
                return Err(io::Error::other(format!("{} goes through a link", target.display())));
            }
            if !obs.progress(&target, 0, f.size()) {
                return Err(cancelled());
            }
            if f.is_dir() {
                fs::create_dir_all(&target)?;
                continue;
            }
            if target.exists() {
                let yes = match always {
                    Some(a) => a,
                    None => match obs.conflict(&target) {
                        Overwrite::Yes => true,
                        Overwrite::No => false,
                        Overwrite::All => *always.insert(true),
                        Overwrite::SkipAll => *always.insert(false),
                        Overwrite::Cancel => return Err(cancelled()),
                    },
                };
                if !yes {
                    continue;
                }
            }
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            // A damaged archive must not truncate the file being replaced.
            let part = part_path(&target);
            let written = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&part)
                .and_then(|mut out| io::copy(&mut f, &mut out))
                .and_then(|_| replace(&part, &target));
            if let Err(e) = written {
                let _ = fs::remove_file(&part);
                return Err(e);
            }
            count += 1;
        }
        Ok(count)
    }

    fn pack(&self, archive: &Path, base: &Path, names: &[String], obs: &mut dyn Observer) -> io::Result<usize> {
        // `create_new`: an existing archive is never overwritten.
        let file = fs::OpenOptions::new().write(true).create_new(true).open(archive)?;
        let result = write_zip(file, archive, base, names, obs);
        if result.is_err() {
            let _ = fs::remove_file(archive);
        }
        result
    }
}

fn write_zip(
    file: File,
    archive: &Path,
    base: &Path,
    names: &[String],
    obs: &mut dyn Observer,
) -> io::Result<usize> {
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default().large_file(true);
    let mut stack: Vec<PathBuf> = names.iter().map(PathBuf::from).collect();
    let mut count = 0;
    while let Some(rel) = stack.pop() {
        let path = base.join(&rel);
        let meta = fs::symlink_metadata(&path)?;
        let name = rel.iter().map(|c| c.to_string_lossy()).collect::<Vec<_>>().join("/");
        if !obs.progress(&path, 0, meta.len()) {
            return Err(cancelled());
        }
        if meta.is_dir() {
            zip.add_directory(name, options)?;
            for child in fs::read_dir(&path)? {
                stack.push(rel.join(child?.file_name()));
            }
        } else if meta.is_file() && !same_file::is_same_file(&path, archive).unwrap_or(false) {
            zip.start_file(name, options)?;
            io::copy(&mut File::open(&path)?, &mut zip)?;
            count += 1;
        }
    }
    zip.finish()?;
    Ok(count)
}
