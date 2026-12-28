use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rc_application::FileSystem;
use rc_domain::Entry;

pub struct LocalFs;

fn entry(name: String, path: &Path, meta: &fs::Metadata) -> Entry {
    let is_link = meta.file_type().is_symlink();
    // A link to a directory is listed (and entered) as a directory.
    let is_dir = if is_link { path.is_dir() } else { meta.is_dir() };
    let mut e = Entry::new(name, is_dir, if is_dir { 0 } else { meta.len() });
    e.is_link = is_link;
    e.modified = meta.modified().ok();
    e.readonly = meta.permissions().readonly();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode() & 0o7777;
        e.mode = Some(mode);
        e.executable = !is_dir && mode & 0o111 != 0;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        e.hidden |= meta.file_attributes() & 2 != 0;
        e.executable = matches!(e.extension().to_lowercase().as_str(), "exe" | "com" | "bat" | "cmd");
    }
    e
}

impl FileSystem for LocalFs {
    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        let mut out = Vec::new();
        for item in fs::read_dir(dir)? {
            let item = item?;
            let path = item.path();
            // Entries that vanish mid-listing are simply left out.
            if let Ok(meta) = fs::symlink_metadata(&path) {
                out.push(entry(item.file_name().to_string_lossy().into_owned(), &path, &meta));
            }
        }
        Ok(out)
    }

    fn stat(&self, path: &Path) -> Option<Entry> {
        let meta = fs::symlink_metadata(path).ok()?;
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        Some(entry(name, path, &meta))
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn same(&self, a: &Path, b: &Path) -> bool {
        // A symlink and its target are different files for our purposes.
        // Comparing identities opens both paths, which would block on a FIFO or device.
        let plain = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.is_file() || m.is_dir());
        if !plain(a) || !plain(b) {
            return a == b;
        }
        same_file::is_same_file(a, b).unwrap_or(false)
    }

    fn create_dir(&self, path: &Path) -> io::Result<()> {
        fs::create_dir_all(path)
    }

    fn copy_file(&self, from: &Path, to: &Path, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<bool> {
        // Checked before opening: opening a FIFO would block forever.
        if !fs::metadata(from)?.is_file() {
            return Err(io::Error::other("not a regular file"));
        }
        let mut input = File::open(from)?;
        let meta = input.metadata()?;
        let part = part_path(to);
        let result = (|| {
            let mut out = OpenOptions::new().write(true).create_new(true).open(&part)?;
            let mut buf = vec![0u8; 256 * 1024];
            let mut done = 0u64;
            loop {
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])?;
                done += n as u64;
                if !progress(done) {
                    return Ok(false);
                }
            }
            if let Ok(t) = meta.modified() {
                let _ = out.set_modified(t);
            }
            drop(out);
            fs::set_permissions(&part, meta.permissions())?;
            replace(&part, to)?;
            Ok(true)
        })();
        if !matches!(result, Ok(true)) {
            let _ = fs::remove_file(&part);
        }
        result
    }

    fn copy_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        let target = fs::read_link(from)?;
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, to);
        #[cfg(windows)]
        return if from.is_dir() {
            std::os::windows::fs::symlink_dir(target, to)
        } else {
            std::os::windows::fs::symlink_file(target, to)
        };
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(path).or_else(|e| {
            if !cfg!(windows) {
                return Err(e);
            }
            let meta = fs::symlink_metadata(path)?;
            // Windows removes directory links with remove_dir, and refuses read-only files.
            if meta.file_type().is_symlink() {
                return fs::remove_dir(path);
            }
            let mut perms = meta.permissions();
            if !perms.readonly() {
                return Err(e);
            }
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            fs::set_permissions(path, perms)?;
            fs::remove_file(path)
        })
    }

    fn remove_dir(&self, path: &Path) -> io::Result<()> {
        fs::remove_dir(path)
    }

    fn open(&self, path: &Path) -> io::Result<Box<dyn Read>> {
        // Opening a FIFO or device would block or never end.
        if !fs::metadata(path)?.is_file() {
            return Err(io::Error::other("not a regular file"));
        }
        Ok(Box::new(File::open(path)?))
    }

    fn create_new(&self, path: &Path) -> io::Result<Box<dyn Write>> {
        Ok(Box::new(OpenOptions::new().write(true).create_new(true).open(path)?))
    }

    fn read(&self, path: &Path, limit: usize) -> io::Result<(Vec<u8>, bool)> {
        let mut data = Vec::new();
        self.open(path)?.take(limit as u64 + 1).read_to_end(&mut data)?;
        let truncated = data.len() > limit;
        data.truncate(limit);
        Ok((data, truncated))
    }

    fn write(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        let existing = fs::symlink_metadata(path).ok();
        // Links are written through, so that they survive an edit.
        if existing.as_ref().is_some_and(|m| m.file_type().is_symlink()) {
            return fs::write(path, data);
        }
        // Otherwise a full disk must not destroy the old contents.
        let part = part_path(path);
        let result = (|| {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&part)?
                .write_all(data)?;
            if let Some(m) = &existing {
                fs::set_permissions(&part, m.permissions())?;
            }
            replace(&part, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&part);
        }
        result
    }

    fn set_attributes(
        &self,
        path: &Path,
        readonly: bool,
        mode: Option<u32>,
        modified: Option<SystemTime>,
    ) -> io::Result<()> {
        if let Some(t) = modified {
            let file = OpenOptions::new()
                .write(true)
                .open(path)
                .or_else(|_| File::open(path))?;
            file.set_modified(t)?;
        }
        let mut perms = fs::metadata(path)?.permissions();
        match mode {
            #[cfg(unix)]
            Some(m) => {
                use std::os::unix::fs::PermissionsExt;
                perms.set_mode(if readonly { m & !0o222 } else { m });
            }
            _ => perms.set_readonly(readonly),
        }
        fs::set_permissions(path, perms)
    }

    fn volumes(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        #[cfg(windows)]
        out.extend(
            (b'A'..=b'Z')
                .map(|c| PathBuf::from(format!("{}:\\", c as char)))
                .filter(|p| p.exists()),
        );
        #[cfg(unix)]
        {
            out.push("/".into());
            out.extend(dirs::home_dir());
            if let Ok(mounts) = fs::read_to_string("/proc/mounts") {
                for point in mounts
                    .lines()
                    .filter(|l| l.starts_with('/'))
                    .filter_map(|l| l.split(' ').nth(1))
                {
                    let p = PathBuf::from(point.replace("\\040", " "));
                    if p.is_dir() && !out.contains(&p) {
                        out.push(p);
                    }
                }
            }
            if let Ok(vols) = fs::read_dir("/Volumes") {
                out.extend(vols.flatten().map(|v| v.path()));
            }
        }
        out
    }

    fn space(&self, path: &Path) -> Option<(u64, u64)> {
        Some((fs4::available_space(path).ok()?, fs4::total_space(path).ok()?))
    }
}

/// A temporary sibling; short, so that long file names still fit.
pub(crate) fn part_path(to: &Path) -> PathBuf {
    to.with_file_name(format!(".rcpart{}", std::process::id()))
}

pub(crate) fn replace(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to).or_else(|e| {
        // Windows refuses to replace a read-only file.
        let Ok(meta) = fs::metadata(to) else { return Err(e) };
        let mut perms = meta.permissions();
        if !cfg!(windows) || !perms.readonly() {
            return Err(e);
        }
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        fs::set_permissions(to, perms)?;
        fs::rename(from, to)
    })
}
