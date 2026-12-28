use std::io::Read;
use std::path::{Path, PathBuf};

use std::collections::BTreeMap;

use rc_domain::{matches_mask, Entry};

use crate::{ArchiveItem, FileSystem, Observer};

pub struct FindQuery {
    pub mask: String,
    /// Case-insensitive (ASCII) text the file must contain; empty matches all.
    pub text: String,
}

const MAX_HITS: usize = 1000;

/// Alt+F7. Unreadable directories are skipped; the observer can stop the search.
pub fn find_files(fs: &dyn FileSystem, root: &Path, q: &FindQuery, obs: &mut dyn Observer) -> Vec<PathBuf> {
    let mut hits = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if hits.len() >= MAX_HITS || !obs.progress(&dir, 0, 0) {
            break;
        }
        for e in fs.list(&dir).unwrap_or_default() {
            let path = dir.join(&e.name);
            if e.is_dir && !e.is_link {
                stack.push(path.clone());
            }
            if matches_mask(&q.mask, &e.name) && (q.text.is_empty() || (!e.is_dir && contains(fs, &path, &q.text)))
            {
                hits.push(path);
            }
        }
    }
    hits.sort();
    hits
}

// Streams the file, keeping an overlap so matches across chunk borders are found.
fn contains(fs: &dyn FileSystem, path: &Path, needle: &str) -> bool {
    let needle = needle.as_bytes().to_ascii_lowercase();
    let Ok(mut r) = fs.open(path) else { return false };
    let mut buf = Vec::new();
    let mut chunk = [0u8; 64 * 1024];
    loop {
        let n = match r.read(&mut chunk) {
            Ok(0) | Err(_) => return false,
            Ok(n) => n,
        };
        buf.extend(chunk[..n].to_ascii_lowercase());
        if buf.windows(needle.len()).any(|w| w == needle) {
            return true;
        }
        buf.drain(..buf.len().saturating_sub(needle.len() - 1));
    }
}

/// (bytes, files) below a path; symlinks are not followed.
pub fn dir_size(fs: &dyn FileSystem, root: &Path, obs: &mut dyn Observer) -> Option<(u64, u64)> {
    let (mut bytes, mut files) = (0, 0);
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if !obs.progress(&dir, 0, 0) {
            return None;
        }
        for e in fs.list(&dir).unwrap_or_default() {
            if e.is_dir && !e.is_link {
                stack.push(dir.join(e.name));
            } else {
                bytes += e.size;
                files += 1;
            }
        }
    }
    Some((bytes, files))
}

/// Child directories in name order, for the directory tree.
pub fn subdirectories(fs: &dyn FileSystem, dir: &Path) -> Vec<PathBuf> {
    let mut names: Vec<String> = fs
        .list(dir)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.is_dir && !e.is_link)
        .map(|e| e.name)
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.into_iter().map(|n| dir.join(n)).collect()
}

/// The direct children of `inner` in a flat archive listing.
pub fn archive_children(items: &[ArchiveItem], inner: &str) -> Vec<Entry> {
    let mut out: BTreeMap<&str, Entry> = BTreeMap::new();
    for item in items {
        let rest = if inner.is_empty() {
            item.path.as_str()
        } else {
            match item.path.strip_prefix(inner).and_then(|r| r.strip_prefix('/')) {
                Some(r) => r,
                None => continue,
            }
        };
        let (name, deeper) = rest.split_once('/').map_or((rest, false), |(n, _)| (n, true));
        if name.is_empty() {
            continue;
        }
        // Directories may be implicit, known only from the paths below them.
        let dir = deeper || item.is_dir;
        let e = out.entry(name).or_insert_with(|| Entry::new(name, dir, 0));
        if !dir {
            e.size = item.size;
            e.modified = item.modified;
        }
    }
    out.into_values().collect()
}
