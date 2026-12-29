//! Archives: ZIP and TAR (plain, gz, bz2, xz) read and write, 7z read and create,
//! and RAR, LZH, ARJ, CAB, ISO, CPIO read through `bsdtar` / `7z`.

use std::cell::RefCell;
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use rc_application::{ArchiveItem, Archiver, Observer, Overwrite};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::local_fs::{part_path, replace};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Zip,
    Tar(Codec),
    /// A single compressed file, not a tar.
    Single(Codec),
    SevenZ,
    External,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Codec {
    None,
    Gz,
    Bz2,
    Xz,
}

fn kind(name: &str) -> Option<Kind> {
    let n = name.to_lowercase();
    let ends = |list: &[&str]| list.iter().any(|e| n.ends_with(e));
    Some(if ends(&[".zip", ".jar"]) {
        Kind::Zip
    } else if ends(&[".tar"]) {
        Kind::Tar(Codec::None)
    } else if ends(&[".tar.gz", ".tgz"]) {
        Kind::Tar(Codec::Gz)
    } else if ends(&[".tar.bz2", ".tbz2"]) {
        Kind::Tar(Codec::Bz2)
    } else if ends(&[".tar.xz", ".txz"]) {
        Kind::Tar(Codec::Xz)
    } else if ends(&[".gz"]) {
        Kind::Single(Codec::Gz)
    } else if ends(&[".bz2"]) {
        Kind::Single(Codec::Bz2)
    } else if ends(&[".xz"]) {
        Kind::Single(Codec::Xz)
    } else if ends(&[".7z"]) {
        Kind::SevenZ
    } else if ends(&[
        ".rar", ".lzh", ".lha", ".arj", ".cab", ".iso", ".cpio", ".arc", ".pak", ".zoo",
    ]) {
        Kind::External
    } else {
        return None;
    })
}

fn kind_of(archive: &Path) -> io::Result<Kind> {
    let name = archive.file_name().unwrap_or_default().to_string_lossy();
    kind(&name).ok_or_else(|| io::Error::other("unknown archive format"))
}

fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "Cancelled")
}

fn other(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

/// `None` for names that would leave the destination (`..`, absolute paths).
fn safe_path(name: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for c in name.components() {
        match c {
            Component::Normal(s) => out.push(s),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

fn slashed(p: &Path) -> String {
    p.iter().map(|c| c.to_string_lossy()).collect::<Vec<_>>().join("/")
}

struct Meta {
    is_dir: bool,
    size: u64,
    #[cfg_attr(not(unix), allow(dead_code))]
    mode: Option<u32>,
    modified: Option<SystemTime>,
}

/// The one place where archive contents reach the file system.
struct Sink<'a> {
    inner: &'a str,
    names: &'a [String],
    dest: &'a Path,
    obs: &'a mut dyn Observer,
    always: Option<bool>,
    count: usize,
}

impl Sink<'_> {
    /// Where an entry goes, if it was asked for.
    fn target(&self, path: &Path) -> io::Result<Option<PathBuf>> {
        let Ok(rel) = path.strip_prefix(self.inner) else {
            return Ok(None);
        };
        let wanted = rel
            .iter()
            .next()
            .is_some_and(|first| self.names.iter().any(|n| first == n.as_str()));
        if !wanted {
            return Ok(None);
        }
        let target = self.dest.join(rel);
        // Refuse to write through a symlink below the destination.
        let through_link = target
            .ancestors()
            .take_while(|a| *a != self.dest)
            .any(|a| fs::symlink_metadata(a).is_ok_and(|m| m.file_type().is_symlink()));
        if through_link {
            return Err(other(format!("{} goes through a link", target.display())));
        }
        Ok(Some(target))
    }

    fn may_write(&mut self, target: &Path) -> io::Result<bool> {
        if fs::symlink_metadata(target).is_err() {
            return Ok(true);
        }
        if let Some(a) = self.always {
            return Ok(a);
        }
        Ok(match self.obs.conflict(target) {
            Overwrite::Yes => true,
            Overwrite::No => false,
            Overwrite::All => *self.always.insert(true),
            Overwrite::SkipAll => *self.always.insert(false),
            Overwrite::Cancel => return Err(cancelled()),
        })
    }

    fn put(&mut self, path: &Path, meta: Meta, data: &mut dyn Read) -> io::Result<()> {
        let Some(target) = self.target(path)? else {
            return Ok(());
        };
        if !self.obs.progress(&target, 0, meta.size) {
            return Err(cancelled());
        }
        if meta.is_dir {
            return fs::create_dir_all(&target);
        }
        if !self.may_write(&target)? {
            return Ok(());
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        // A damaged archive must not truncate the file being replaced.
        let part = part_path(&target);
        let written = (|| {
            let mut out = fs::OpenOptions::new().write(true).create_new(true).open(&part)?;
            io::copy(data, &mut out)?;
            if let Some(t) = meta.modified {
                let _ = out.set_modified(t);
            }
            drop(out);
            #[cfg(unix)]
            if let Some(m) = meta.mode {
                use std::os::unix::fs::PermissionsExt;
                // Never restore setuid and friends from an archive.
                fs::set_permissions(&part, fs::Permissions::from_mode(m & 0o777 | 0o400))?;
            }
            replace(&part, &target)
        })();
        if written.is_err() {
            let _ = fs::remove_file(&part);
        }
        written?;
        self.count += 1;
        Ok(())
    }

    /// Only links that stay inside the tree being extracted are recreated.
    fn link(&mut self, path: &Path, to: &Path) -> io::Result<()> {
        let Some(target) = self.target(path)? else {
            return Ok(());
        };
        if safe_path(to).is_none() || !self.may_write(&target)? {
            return Ok(());
        }
        #[cfg(unix)]
        {
            let _ = fs::remove_file(&target);
            std::os::unix::fs::symlink(to, &target)?;
            self.count += 1;
        }
        Ok(())
    }
}

fn decoder(archive: &Path, codec: Codec) -> io::Result<Box<dyn Read>> {
    let file = BufReader::new(File::open(archive)?);
    Ok(match codec {
        Codec::None => Box::new(file),
        Codec::Gz => Box::new(flate2::read::MultiGzDecoder::new(file)),
        Codec::Bz2 => Box::new(bzip2::read::MultiBzDecoder::new(file)),
        Codec::Xz => Box::new(lzma_rust2::XzReader::new(file, true)),
    })
}

enum Encoder {
    None(File),
    Gz(flate2::write::GzEncoder<File>),
    Bz2(bzip2::write::BzEncoder<File>),
    Xz(Box<lzma_rust2::XzWriter<File>>),
}

impl Encoder {
    fn new(file: File, codec: Codec) -> io::Result<Encoder> {
        Ok(match codec {
            Codec::None => Encoder::None(file),
            Codec::Gz => Encoder::Gz(flate2::write::GzEncoder::new(file, Default::default())),
            Codec::Bz2 => Encoder::Bz2(bzip2::write::BzEncoder::new(file, Default::default())),
            Codec::Xz => Encoder::Xz(Box::new(lzma_rust2::XzWriter::new(
                file,
                lzma_rust2::XzOptions::with_preset(6),
            )?)),
        })
    }

    fn finish(self) -> io::Result<()> {
        match self {
            Encoder::None(mut f) => f.flush(),
            Encoder::Gz(e) => e.finish().map(drop),
            Encoder::Bz2(e) => e.finish().map(drop),
            Encoder::Xz(e) => e.finish().map(drop),
        }
    }
}

impl Write for Encoder {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Encoder::None(w) => w.write(buf),
            Encoder::Gz(w) => w.write(buf),
            Encoder::Bz2(w) => w.write(buf),
            Encoder::Xz(w) => w.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Encoder::None(w) => w.flush(),
            Encoder::Gz(w) => w.flush(),
            Encoder::Bz2(w) => w.flush(),
            Encoder::Xz(w) => w.flush(),
        }
    }
}

/// `x.log.gz` holds `x.log`.
fn single_name(archive: &Path) -> String {
    archive.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

fn zip_time(t: Option<zip::DateTime>) -> Option<SystemTime> {
    let naive = NaiveDateTime::try_from(t?).ok()?;
    Local.from_local_datetime(&naive).earliest().map(SystemTime::from)
}

fn zip_options(meta: &fs::Metadata) -> SimpleFileOptions {
    let mut options = SimpleFileOptions::default().large_file(meta.len() >= u32::MAX as u64);
    if let Ok(t) = meta.modified() {
        if let Ok(t) = zip::DateTime::try_from(DateTime::<Local>::from(t).naive_local()) {
            options = options.last_modified_time(t);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        options = options.unix_permissions(meta.permissions().mode() & 0o777);
    }
    options
}

/// Walks `names` under `base`, calling `each` with (disk path, name in the archive).
fn walk(
    base: &Path,
    inner: &str,
    names: &[String],
    skip: &Path,
    obs: &mut dyn Observer,
    each: &mut dyn FnMut(&Path, &str, &fs::Metadata) -> io::Result<()>,
) -> io::Result<usize> {
    let mut stack: Vec<PathBuf> = names.iter().rev().map(PathBuf::from).collect();
    let mut count = 0;
    while let Some(rel) = stack.pop() {
        let path = base.join(&rel);
        let meta = fs::symlink_metadata(&path)?;
        if !obs.progress(&path, 0, meta.len()) {
            return Err(cancelled());
        }
        let name = match inner {
            "" => slashed(&rel),
            dir => format!("{dir}/{}", slashed(&rel)),
        };
        if meta.is_dir() {
            each(&path, &name, &meta)?;
            for child in fs::read_dir(&path)? {
                stack.push(rel.join(child?.file_name()));
            }
        } else if (meta.is_file() || meta.file_type().is_symlink())
            && !same_file::is_same_file(&path, skip).unwrap_or(false)
        {
            each(&path, &name, &meta)?;
            count += 1;
        }
    }
    Ok(count)
}

fn zip_add(zip: &mut ZipWriter<File>, path: &Path, name: &str, meta: &fs::Metadata) -> io::Result<()> {
    if meta.is_dir() {
        zip.add_directory(name, zip_options(meta))?;
    } else if meta.is_file() {
        zip.start_file(name, zip_options(meta))?;
        io::copy(&mut File::open(path)?, zip)?;
    }
    Ok(())
}

fn tar_add(tar: &mut tar::Builder<Encoder>, path: &Path, name: &str, meta: &fs::Metadata) -> io::Result<()> {
    if meta.is_dir() {
        tar.append_dir(name, path)
    } else {
        // Regular files and symlinks; links are stored, not followed.
        tar.append_path_with_name(path, name)
    }
}

fn tar_builder(file: File, codec: Codec) -> io::Result<tar::Builder<Encoder>> {
    let mut tar = tar::Builder::new(Encoder::new(file, codec)?);
    tar.follow_symlinks(false);
    Ok(tar)
}

/// Creates `archive` from scratch in the already opened `file`.
fn create(
    file: File,
    archive: &Path,
    format: Kind,
    base: &Path,
    names: &[String],
    obs: &mut dyn Observer,
) -> io::Result<usize> {
    match format {
        Kind::Zip => {
            let mut zip = ZipWriter::new(file);
            let count = walk(base, "", names, archive, obs, &mut |p, n, m| zip_add(&mut zip, p, n, m))?;
            zip.finish()?;
            Ok(count)
        }
        Kind::Tar(codec) => {
            let mut tar = tar_builder(file, codec)?;
            let count = walk(base, "", names, archive, obs, &mut |p, n, m| tar_add(&mut tar, p, n, m))?;
            tar.into_inner()?.finish()?;
            Ok(count)
        }
        Kind::Single(codec) => {
            let [one] = names else {
                return Err(other("this format holds exactly one file; use .tar.gz"));
            };
            let mut input = File::open(base.join(one))?;
            if !input.metadata()?.is_file() {
                return Err(other("this format holds exactly one file; use .tar.gz"));
            }
            let mut out = Encoder::new(file, codec)?;
            io::copy(&mut input, &mut out)?;
            out.finish()?;
            Ok(1)
        }
        Kind::SevenZ => {
            let mut sz = sevenz_rust2::ArchiveWriter::new(file).map_err(other)?;
            let count = walk(base, "", names, archive, obs, &mut |p, n, m| {
                if m.is_dir() {
                    let entry = sevenz_rust2::ArchiveEntry::new_directory(n);
                    sz.push_archive_entry::<File>(entry, None).map_err(other)?;
                } else if m.is_file() {
                    let entry = sevenz_rust2::ArchiveEntry::from_path(p, n.to_string());
                    sz.push_archive_entry(entry, Some(File::open(p)?)).map_err(other)?;
                }
                Ok(())
            })?;
            sz.finish()?;
            Ok(count)
        }
        Kind::External => Err(other("this format can only be read")),
    }
}

/// Rewrites an archive into a sibling file, then swaps it in.
fn rewrite(archive: &Path, build: impl FnOnce(File) -> io::Result<usize>) -> io::Result<usize> {
    let part = part_path(archive);
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&part)?;
    let result = build(file).and_then(|n| {
        fs::set_permissions(&part, fs::metadata(archive)?.permissions())?;
        replace(&part, archive)?;
        Ok(n)
    });
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

fn below(path: &str, roots: &[String]) -> bool {
    roots
        .iter()
        .any(|r| path == r || path.strip_prefix(r.as_str()).is_some_and(|rest| rest.starts_with('/')))
}

/// Copies an archive without `drop`, then lets `extra` append new entries.
fn update(
    archive: &Path,
    drop: &[String],
    additions: Option<(&str, &Path, &[String])>,
    obs: &mut dyn Observer,
) -> io::Result<usize> {
    match kind_of(archive)? {
        Kind::Zip => {
            let mut old = ZipArchive::new(File::open(archive)?)?;
            rewrite(archive, |file| {
                let mut zip = ZipWriter::new(file);
                for i in 0..old.len() {
                    let entry = old.by_index_raw(i)?;
                    let name = entry.name()?.trim_end_matches('/').to_string();
                    if !below(&name, drop) {
                        // Raw copy: nothing is recompressed, and passwords survive.
                        zip.raw_copy_file(entry)?;
                    }
                }
                let mut count = 0;
                if let Some((inner, base, names)) = additions {
                    count = walk(base, inner, names, archive, obs, &mut |p, n, m| {
                        zip_add(&mut zip, p, n, m)
                    })?;
                }
                zip.finish()?;
                Ok(count)
            })
        }
        Kind::Tar(codec) => rewrite(archive, |file| {
            let mut tar = tar_builder(file, codec)?;
            for entry in tar::Archive::new(decoder(archive, codec)?).entries()? {
                let mut entry = entry?;
                let path = entry.path()?.into_owned();
                let name = slashed(&safe_path(&path).unwrap_or_default());
                if below(&name, drop) {
                    continue;
                }
                let mut header = entry.header().clone();
                match entry.link_name()?.map(|l| l.into_owned()) {
                    Some(to) => tar.append_link(&mut header, &path, to)?,
                    None => tar.append_data(&mut header, &path, &mut entry)?,
                }
            }
            let mut count = 0;
            if let Some((inner, base, names)) = additions {
                count = walk(base, inner, names, archive, obs, &mut |p, n, m| {
                    tar_add(&mut tar, p, n, m)
                })?;
            }
            tar.into_inner()?.finish()?;
            Ok(count)
        }),
        _ => Err(other("this archive format cannot be changed")),
    }
}

/// Unpacks a RAR, LZH, ARJ, ... with an external program into a private directory.
fn external_unpack(archive: &Path) -> io::Result<tempdir::TempDir> {
    let dir = tempdir::TempDir::new()?;
    let is = |list: &[&str]| {
        archive
            .extension()
            .is_some_and(|e| list.iter().any(|x| e.eq_ignore_ascii_case(x)))
    };
    let (arj, ancient) = (is(&["arj"]), is(&["arc", "pak", "zoo"]));
    // Windows and macOS ship libarchive's tar; elsewhere it is `bsdtar`.
    let bsdtar = if cfg!(any(windows, target_os = "macos")) {
        "tar"
    } else {
        "bsdtar"
    };
    let mut command = if ancient {
        // `unar` (The Unarchiver) is what still reads the BBS-era formats.
        let mut c = Command::new("unar");
        c.args(["-quiet", "-no-directory", "-output-directory"])
            .arg(dir.path())
            .arg("--")
            .arg(archive);
        c
    } else if arj {
        let mut c = Command::new("7z");
        let mut out = std::ffi::OsString::from("-o");
        out.push(dir.path());
        c.args(["x", "-y", "-p-"]).arg(out).arg("--").arg(archive);
        c
    } else {
        let mut c = Command::new(bsdtar);
        c.arg("-xf").arg(archive).arg("-C").arg(dir.path());
        c
    };
    let program = command.get_program().to_string_lossy().into_owned();
    let output = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .output()
        .map_err(|e| other(format!("this format needs the `{program}` program: {e}")))?;
    if !output.status.success() {
        return Err(other(String::from_utf8_lossy(&output.stderr).trim()));
    }
    Ok(dir)
}

pub(crate) mod tempdir {
    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};

    /// A directory only this user can read, removed on drop.
    pub struct TempDir(PathBuf);

    impl TempDir {
        pub fn new() -> io::Result<TempDir> {
            let nanos = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
            let dir = std::env::temp_dir().join(format!("rcmd-{}-{nanos}", std::process::id()));
            #[cfg_attr(not(unix), allow(unused_mut))]
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            // Fails if the path exists, so nobody else can have planted it.
            builder.create(&dir)?;
            Ok(TempDir(dir))
        }

        pub fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

/// Visits every entry of an unpacked external archive without following links.
fn unpacked(root: &Path, each: &mut dyn FnMut(&Path, &Path, &fs::Metadata) -> io::Result<()>) -> io::Result<()> {
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        for child in fs::read_dir(root.join(&rel))? {
            let rel = rel.join(child?.file_name());
            let path = root.join(&rel);
            let meta = fs::symlink_metadata(&path)?;
            each(&rel, &path, &meta)?;
            if meta.is_dir() {
                stack.push(rel);
            }
        }
    }
    Ok(())
}

pub struct Archives;

impl Archiver for Archives {
    fn handles(&self, name: &str) -> bool {
        kind(name).is_some()
    }

    fn writable(&self, name: &str) -> bool {
        matches!(kind(name), Some(Kind::Zip | Kind::Tar(_)))
    }

    fn list(&self, archive: &Path) -> io::Result<Vec<ArchiveItem>> {
        let mut out = Vec::new();
        let mut push = |path: &Path, is_dir, size, modified| {
            if let Some(path) = safe_path(path) {
                out.push(ArchiveItem {
                    path: slashed(&path),
                    is_dir,
                    size,
                    modified,
                });
            }
        };
        match kind_of(archive)? {
            Kind::Zip => {
                let mut zip = ZipArchive::new(File::open(archive)?)?;
                for i in 0..zip.len() {
                    let f = zip.by_index_raw(i)?;
                    push(
                        Path::new(&*f.name()?),
                        f.is_dir(),
                        f.size(),
                        zip_time(f.last_modified()),
                    );
                }
            }
            Kind::Tar(codec) => {
                for entry in tar::Archive::new(decoder(archive, codec)?).entries()? {
                    let entry = entry?;
                    let h = entry.header();
                    let modified = h
                        .mtime()
                        .ok()
                        .map(|s| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(s));
                    push(&entry.path()?, h.entry_type().is_dir(), entry.size(), modified);
                }
            }
            Kind::Single(_) => push(Path::new(&single_name(archive)), false, 0, None),
            Kind::SevenZ => {
                let sz = sevenz_rust2::Archive::open(archive).map_err(other)?;
                for f in &sz.files {
                    push(Path::new(&f.name), f.is_directory, f.size, None);
                }
            }
            Kind::External => {
                // ponytail: unpacks to list; parse `bsdtar -tv` if large archives get slow.
                let dir = external_unpack(archive)?;
                unpacked(dir.path(), &mut |rel, _, m| {
                    push(rel, m.is_dir(), m.len(), m.modified().ok());
                    Ok(())
                })?;
            }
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
        let mut sink = Sink {
            inner,
            names,
            dest,
            obs,
            always: None,
            count: 0,
        };
        match kind_of(archive)? {
            Kind::Zip => {
                let mut zip = ZipArchive::new(File::open(archive)?)?;
                let mut password: Option<String> = None;
                for i in 0..zip.len() {
                    let (name, encrypted) = {
                        let f = zip.by_index_raw(i)?;
                        (PathBuf::from(&*f.name()?), f.encrypted())
                    };
                    let Some(path) = safe_path(&name) else { continue };
                    if sink.target(&path)?.is_none() {
                        continue;
                    }
                    let mut f = if encrypted {
                        if password.is_none() {
                            password = Some(sink.obs.password(archive).ok_or_else(cancelled)?);
                        }
                        zip.by_index_decrypt(i, password.as_deref().unwrap_or_default().as_bytes())?
                    } else {
                        zip.by_index(i)?
                    };
                    let meta = Meta {
                        is_dir: f.is_dir(),
                        size: f.size(),
                        mode: f.unix_mode(),
                        modified: zip_time(f.last_modified()),
                    };
                    sink.put(&path, meta, &mut f)?;
                }
            }
            Kind::Tar(codec) => {
                for entry in tar::Archive::new(decoder(archive, codec)?).entries()? {
                    let mut entry = entry?;
                    let Some(path) = safe_path(&entry.path()?) else {
                        continue;
                    };
                    let h = entry.header();
                    let kind = h.entry_type();
                    let meta = Meta {
                        is_dir: kind.is_dir(),
                        size: entry.size(),
                        mode: h.mode().ok(),
                        modified: h
                            .mtime()
                            .ok()
                            .map(|s| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(s)),
                    };
                    if kind.is_symlink() {
                        if let Some(to) = entry.link_name()? {
                            sink.link(&path, &to)?;
                        }
                    } else if kind.is_dir() || kind.is_file() {
                        sink.put(&path, meta, &mut entry)?;
                    }
                }
            }
            Kind::Single(codec) => {
                let meta = Meta {
                    is_dir: false,
                    size: 0,
                    mode: None,
                    modified: None,
                };
                sink.put(Path::new(&single_name(archive)), meta, &mut decoder(archive, codec)?)?;
            }
            Kind::SevenZ => {
                let mut password = sevenz_rust2::Password::empty();
                if sevenz_rust2::ArchiveReader::open(archive, password.clone()).is_err() {
                    let asked = sink.obs.password(archive).ok_or_else(cancelled)?;
                    password = sevenz_rust2::Password::from(asked.as_str());
                }
                let mut reader = sevenz_rust2::ArchiveReader::open(archive, password).map_err(other)?;
                let failure = RefCell::new(None);
                reader
                    .for_each_entries(|f, data| {
                        let Some(path) = safe_path(Path::new(&f.name)) else {
                            return Ok(true);
                        };
                        let meta = Meta {
                            is_dir: f.is_directory,
                            size: f.size,
                            mode: None,
                            modified: None,
                        };
                        match sink.put(&path, meta, data) {
                            Ok(()) => Ok(true),
                            Err(e) => {
                                *failure.borrow_mut() = Some(e);
                                Err(io::Error::other("stopped").into())
                            }
                        }
                    })
                    .map_err(|e| failure.borrow_mut().take().unwrap_or_else(|| other(e)))?;
            }
            Kind::External => {
                let dir = external_unpack(archive)?;
                unpacked(dir.path(), &mut |rel, path, m| {
                    if m.file_type().is_symlink() {
                        return sink.link(rel, &fs::read_link(path)?);
                    }
                    #[cfg(unix)]
                    let mode = Some(std::os::unix::fs::PermissionsExt::mode(&m.permissions()));
                    #[cfg(not(unix))]
                    let mode = None;
                    let meta = Meta {
                        is_dir: m.is_dir(),
                        size: m.len(),
                        mode,
                        modified: m.modified().ok(),
                    };
                    if m.is_dir() {
                        sink.put(rel, meta, &mut io::empty())
                    } else {
                        sink.put(rel, meta, &mut File::open(path)?)
                    }
                })?;
            }
        }
        Ok(sink.count)
    }

    fn pack(&self, archive: &Path, base: &Path, names: &[String], obs: &mut dyn Observer) -> io::Result<usize> {
        let format = kind_of(archive)?;
        // `create_new`: an existing archive is never overwritten.
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(archive)?;
        let result = create(file, archive, format, base, names, obs);
        if result.is_err() {
            let _ = fs::remove_file(archive);
        }
        result
    }

    fn remove(&self, archive: &Path, paths: &[String], obs: &mut dyn Observer) -> io::Result<()> {
        update(archive, paths, None, obs).map(drop)
    }

    fn add(
        &self,
        archive: &Path,
        inner: &str,
        base: &Path,
        names: &[String],
        obs: &mut dyn Observer,
    ) -> io::Result<usize> {
        let replaced: Vec<String> = names
            .iter()
            .filter(|n| base.join(n).is_file())
            .map(|n| {
                if inner.is_empty() {
                    n.clone()
                } else {
                    format!("{inner}/{n}")
                }
            })
            .collect();
        update(archive, &replaced, Some((inner, base, names)), obs)
    }
}
