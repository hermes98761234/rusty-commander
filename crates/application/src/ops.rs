use std::fmt;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use crate::{FileSystem, Observer, Overwrite};

#[derive(Debug)]
pub enum OpError {
    Cancelled,
    SameFile(PathBuf),
    IntoItself(PathBuf),
    NotADirectory(PathBuf),
    Io(PathBuf, io::Error),
}

impl fmt::Display for OpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => write!(f, "Cancelled"),
            Self::SameFile(p) => write!(f, "Cannot copy a file to itself: {}", p.display()),
            Self::IntoItself(p) => write!(f, "Cannot copy a directory into itself: {}", p.display()),
            Self::NotADirectory(p) => write!(f, "Not a directory: {}", p.display()),
            Self::Io(p, e) => write!(f, "{}: {e}", p.display()),
        }
    }
}

trait At<T> {
    fn at(self, p: &Path) -> Result<T, OpError>;
}

impl<T> At<T> for io::Result<T> {
    fn at(self, p: &Path) -> Result<T, OpError> {
        self.map_err(|e| OpError::Io(p.to_path_buf(), e))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub done: usize,
    pub skipped: usize,
}

/// F5 copy / F6 rename-or-move.
pub struct Transfer<'a> {
    pub sources: &'a [PathBuf],
    /// Absolute. An existing directory receives the sources; otherwise it is the
    /// new name of a single source, or a directory to create for several.
    pub dest: &'a Path,
    pub move_files: bool,
    /// When false, existing files are replaced without asking.
    pub confirm_overwrite: bool,
}

struct Run<'a> {
    fs: &'a dyn FileSystem,
    obs: &'a mut dyn Observer,
    move_files: bool,
    always: Option<bool>,
    report: Report,
}

pub fn transfer(fs: &dyn FileSystem, t: Transfer, obs: &mut dyn Observer) -> Result<Report, OpError> {
    let into_dir = fs.is_dir(t.dest);
    if t.sources.len() > 1 && !into_dir {
        if fs.stat(t.dest).is_some() {
            return Err(OpError::NotADirectory(t.dest.to_path_buf()));
        }
        fs.create_dir(t.dest).at(t.dest)?;
    }
    let into_dir = into_dir || t.sources.len() > 1;
    let mut run = Run {
        fs,
        obs,
        move_files: t.move_files,
        always: (!t.confirm_overwrite).then_some(true),
        report: Report::default(),
    };
    for src in t.sources {
        let name = src.file_name().ok_or_else(|| OpError::SameFile(src.clone()))?;
        let mut target = if into_dir {
            t.dest.join(name)
        } else {
            t.dest.to_path_buf()
        };
        // `a` -> `A` on a case-insensitive volume: the "existing directory" is the source.
        if into_dir && t.sources.len() == 1 && fs.same(src, t.dest) && t.move_files {
            target = t.dest.to_path_buf();
        }
        if fs.same(src, &target) {
            if t.move_files && src.file_name() != target.file_name() {
                fs.rename(src, &target).at(src)?;
                run.report.done += 1;
                continue;
            }
            return Err(OpError::SameFile(src.clone()));
        }
        let is_real_dir = fs.stat(src).is_some_and(|e| e.is_dir && !e.is_link);
        if is_real_dir && target.ancestors().skip(1).any(|a| fs.same(a, src)) {
            return Err(OpError::IntoItself(src.clone()));
        }
        run.one(src, &target)?;
    }
    Ok(run.report)
}

impl Run<'_> {
    fn one(&mut self, src: &Path, dst: &Path) -> Result<(), OpError> {
        let meta = self
            .fs
            .stat(src)
            .ok_or_else(|| OpError::Io(src.into(), io::ErrorKind::NotFound.into()))?;
        if !self.obs.progress(src, 0, meta.size) {
            return Err(OpError::Cancelled);
        }
        let existing = self.fs.stat(dst);
        // A cheap rename covers most moves; it fails across volumes.
        if self.move_files && existing.is_none() && self.fs.rename(src, dst).is_ok() {
            self.report.done += 1;
            return Ok(());
        }
        if meta.is_dir && !meta.is_link {
            if !self.fs.is_dir(dst) {
                self.fs.create_dir(dst).at(dst)?;
            }
            for child in self.fs.list(src).at(src)? {
                self.one(&src.join(&child.name), &dst.join(&child.name))?;
            }
            if self.move_files {
                // Fails harmlessly when skipped files remain inside.
                let _ = self.fs.remove_dir(src);
            }
            return Ok(());
        }
        if let Some(old) = existing {
            if self.fs.same(src, dst) {
                return Err(OpError::SameFile(src.into()));
            }
            if old.is_dir && !old.is_link {
                return Err(OpError::Io(dst.into(), io::Error::other("is a directory")));
            }
            if !self.may_overwrite(dst)? {
                self.report.skipped += 1;
                return Ok(());
            }
            // Never write through a destination symlink.
            if old.is_link || meta.is_link {
                self.fs.remove_file(dst).at(dst)?;
            }
        }
        if meta.is_link {
            self.fs.copy_link(src, dst).at(src)?;
        } else {
            let obs = &mut *self.obs;
            let complete = self
                .fs
                .copy_file(src, dst, &mut |n| obs.progress(src, n, meta.size))
                .at(src)?;
            if !complete {
                return Err(OpError::Cancelled);
            }
        }
        if self.move_files {
            self.fs.remove_file(src).at(src)?;
        }
        self.report.done += 1;
        Ok(())
    }

    fn may_overwrite(&mut self, dst: &Path) -> Result<bool, OpError> {
        if let Some(a) = self.always {
            return Ok(a);
        }
        Ok(match self.obs.conflict(dst) {
            Overwrite::Yes => true,
            Overwrite::No => false,
            Overwrite::All => *self.always.insert(true),
            Overwrite::SkipAll => *self.always.insert(false),
            Overwrite::Cancel => return Err(OpError::Cancelled),
        })
    }
}

/// F8. Symlinks are removed, never followed.
pub fn delete(fs: &dyn FileSystem, targets: &[PathBuf], obs: &mut dyn Observer) -> Result<Report, OpError> {
    fn one(fs: &dyn FileSystem, p: &Path, obs: &mut dyn Observer, r: &mut Report) -> Result<(), OpError> {
        if !obs.progress(p, 0, 0) {
            return Err(OpError::Cancelled);
        }
        let meta = fs
            .stat(p)
            .ok_or_else(|| OpError::Io(p.into(), io::ErrorKind::NotFound.into()))?;
        if meta.is_dir && !meta.is_link {
            for child in fs.list(p).at(p)? {
                one(fs, &p.join(child.name), obs, r)?;
            }
            fs.remove_dir(p).at(p)?;
        } else {
            fs.remove_file(p).at(p)?;
        }
        r.done += 1;
        Ok(())
    }
    let mut report = Report::default();
    for t in targets {
        one(fs, t, obs, &mut report)?;
    }
    Ok(report)
}

/// Splits `file` into `name.001`, `name.002`, ... of at most `part` bytes in `dest`.
pub fn split(
    fs: &dyn FileSystem,
    file: &Path,
    dest: &Path,
    part: u64,
    obs: &mut dyn Observer,
) -> Result<usize, OpError> {
    let total = fs.stat(file).map_or(0, |e| e.size);
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if part == 0 {
        return Err(OpError::Io(
            file.into(),
            io::Error::other("part size must be above zero"),
        ));
    }
    let mut input = fs.open(file).at(file)?;
    let mut buf = vec![0u8; 64 * 1024];
    let (mut parts, mut written, mut in_part) = (0usize, 0u64, 0u64);
    let mut out: Option<Box<dyn Write>> = None;
    loop {
        let n = input.read(&mut buf).at(file)?;
        if n == 0 {
            break;
        }
        let mut chunk = &buf[..n];
        while !chunk.is_empty() {
            if out.is_none() || in_part == part {
                parts += 1;
                let p = dest.join(format!("{name}.{parts:03}"));
                out = Some(fs.create_new(&p).at(&p)?);
                in_part = 0;
            }
            let take = chunk.len().min((part - in_part).min(usize::MAX as u64) as usize);
            if let Some(o) = out.as_mut() {
                o.write_all(&chunk[..take]).at(dest)?;
            }
            chunk = &chunk[take..];
            in_part += take as u64;
            written += take as u64;
        }
        if !obs.progress(file, written, total) {
            return Err(OpError::Cancelled);
        }
    }
    Ok(parts)
}

/// Joins `name.001`, `name.002`, ... starting from the `.001` file into `dest/name`.
pub fn merge(fs: &dyn FileSystem, first: &Path, dest: &Path, obs: &mut dyn Observer) -> Result<usize, OpError> {
    let file = first.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let Some(name) = file.strip_suffix(".001") else {
        return Err(OpError::Io(first.into(), io::Error::other("select the .001 part")));
    };
    let target = dest.join(name);
    let out = fs.create_new(&target).at(&target)?;
    let result = join_parts(fs, first, name, out, &target, obs);
    if result.is_err() {
        let _ = fs.remove_file(&target);
    }
    result
}

fn join_parts(
    fs: &dyn FileSystem,
    first: &Path,
    name: &str,
    mut out: Box<dyn Write>,
    target: &Path,
    obs: &mut dyn Observer,
) -> Result<usize, OpError> {
    let mut buf = vec![0u8; 64 * 1024];
    let mut parts = 0;
    loop {
        let part = first.with_file_name(format!("{name}.{:03}", parts + 1));
        if fs.stat(&part).is_none() {
            break;
        }
        let mut input = fs.open(&part).at(&part)?;
        loop {
            let n = input.read(&mut buf).at(&part)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).at(target)?;
            if !obs.progress(&part, 0, 0) {
                return Err(OpError::Cancelled);
            }
        }
        parts += 1;
    }
    out.flush().at(target)?;
    Ok(parts)
}
