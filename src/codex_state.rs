//! Shared helpers for read-only desktop state, scoped to a single instance.
use rusqlite::{Connection, OpenFlags};
use std::{
    cmp::Reverse,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

pub(crate) fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

pub(crate) fn databases(home: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(home) else {
        return Vec::new();
    };
    let mut versions: Vec<_> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let suffix = name
                .to_str()?
                .strip_prefix("state_")?
                .strip_suffix(".sqlite")?;
            if !suffix.bytes().all(|b| b.is_ascii_digit()) || !entry.file_type().ok()?.is_file() {
                return None;
            }
            Some((Reverse(suffix.parse::<u32>().ok()?), entry.path()))
        })
        .collect();
    versions.sort_unstable();
    versions.into_iter().map(|(_, path)| path).collect()
}

pub(crate) fn read_only(path: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_millis(40))?;
    Ok(db)
}
