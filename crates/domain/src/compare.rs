use std::time::Duration;

use crate::Entry;

/// "Compare directories": names of files in `a` that are absent from `b`,
/// or newer / of another size than their namesake in `b`.
pub fn differing(a: &[Entry], b: &[Entry]) -> Vec<String> {
    a.iter()
        .filter(|e| !e.is_dir)
        .filter(|e| match b.iter().find(|o| !o.is_dir && o.name == e.name) {
            None => true,
            Some(o) => {
                let newer = match (e.modified, o.modified) {
                    // FAT timestamps have 2 s granularity.
                    (Some(x), Some(y)) => x.duration_since(y).is_ok_and(|d| d > Duration::from_secs(2)),
                    _ => false,
                };
                newer || (e.size != o.size && e.modified >= o.modified)
            }
        })
        .map(|e| e.name.clone())
        .collect()
}
