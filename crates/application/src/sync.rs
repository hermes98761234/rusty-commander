//! Disk menu: synchronise directories and disk cleanup.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rc_domain::Entry;

use crate::{FileSystem, Observer};

/// (from, to) pairs that bring two trees up to date: files missing on one side, and newer
/// versions of files present on both. Nothing is ever deleted. `None` if cancelled.
pub fn sync_plan(
    fs: &dyn FileSystem,
    a: &Path,
    b: &Path,
    obs: &mut dyn Observer,
) -> Option<Vec<(PathBuf, PathBuf)>> {
    let mut plan = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let (da, db) = (a.join(&rel), b.join(&rel));
        if !obs.progress(&da, 0, 0) {
            return None;
        }
        // An unreadable directory must not look empty, or it would be "completed" wrongly.
        let list = |d: &Path| match fs.stat(d) {
            Some(_) => fs.list(d).ok(),
            None => Some(Vec::new()),
        };
        let (Some(la), Some(lb)) = (list(&da), list(&db)) else {
            continue;
        };
        let find = |l: &[Entry], n: &str| l.iter().find(|e| e.name == n).cloned();
        for (from, to, src, other, both_ways) in [(&da, &db, &la, &lb, true), (&db, &da, &lb, &la, false)] {
            for e in src.iter().filter(|e| !e.is_link) {
                let twin = find(other, &e.name);
                match (&twin, e.is_dir) {
                    // Each pair of directories is walked once.
                    (Some(t), true) if t.is_dir && !t.is_link && both_ways => stack.push(rel.join(&e.name)),
                    (None, true) => stack.push(rel.join(&e.name)),
                    (None, false) => plan.push((from.join(&e.name), to.join(&e.name))),
                    (Some(t), false) if !t.is_dir && !t.is_link => {
                        let newer = match (e.modified, t.modified) {
                            (Some(x), Some(y)) => x.duration_since(y).is_ok_and(|d| d > Duration::from_secs(2)),
                            _ => false,
                        };
                        if newer {
                            plan.push((from.join(&e.name), to.join(&e.name)));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    plan.sort();
    Some(plan)
}

/// The `limit` biggest files below `root`, biggest first.
pub fn largest_files(
    fs: &dyn FileSystem,
    root: &Path,
    limit: usize,
    obs: &mut dyn Observer,
) -> Vec<(u64, PathBuf)> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if !obs.progress(&dir, 0, 0) {
            break;
        }
        for e in fs.list(&dir).unwrap_or_default() {
            if e.is_dir && !e.is_link {
                stack.push(dir.join(e.name));
            } else if !e.is_link {
                found.push((e.size, dir.join(e.name)));
            }
        }
        if found.len() > limit * 20 {
            found.sort_by(|a, b| b.cmp(a));
            found.truncate(limit);
        }
    }
    found.sort_by(|a, b| b.cmp(a));
    found.truncate(limit);
    found
}
