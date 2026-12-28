//! Read complete lines only. Each checkpoint and the corresponding inserts
//! share one savepoint, including replacement of compressed archives.
use super::parser::{Row, State};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

const CHUNK: usize = 256 * 1024;
const LIMIT: usize = 32 * 1024 * 1024;
type Failure = Box<dyn std::error::Error>;
type Scan<T> = Result<T, Failure>;

#[cfg(windows)]
fn reparse(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x400 != 0
}
#[cfg(not(windows))]
fn reparse(meta: &fs::Metadata) -> bool {
    meta.is_symlink()
}

fn walk(folder: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    let meta = match fs::symlink_metadata(folder) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    if reparse(&meta) {
        return Ok(());
    }
    if !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "会话目录路径指向普通文件",
        ));
    }
    walk_entries(fs::read_dir(folder)?, files)
}

// One locked directory must not hide its readable siblings. Keep the first
// error for the progress report and for rebuild's all-or-nothing decision.
fn walk_entries(
    entries: impl Iterator<Item = io::Result<fs::DirEntry>>,
    files: &mut Vec<PathBuf>,
) -> io::Result<()> {
    let mut failure = None;
    for item in entries {
        let result = item.and_then(|entry| {
            let kind = entry.file_type()?;
            if kind.is_dir() {
                return walk(&entry.path(), files);
            }
            if kind.is_file() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.ends_with(".jsonl") || name.ends_with(".jsonl.zst") {
                    files.push(entry.path());
                }
            }
            Ok(())
        });
        if let Err(err) = result {
            failure.get_or_insert(err);
        }
    }
    failure.map_or(Ok(()), Err)
}

pub(super) fn files(home: &Path) -> (Vec<PathBuf>, bool) {
    let mut paths = Vec::new();
    let mut failed = false;
    for dir in ["sessions", "archived_sessions"] {
        if walk(&home.join(dir), &mut paths).is_err() {
            failed = true;
        }
    }
    let plain: HashSet<_> = paths
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
        .cloned()
        .collect();
    paths.retain(|p| {
        p.extension().is_none_or(|e| e != "zst") || !plain.contains(&p.with_extension(""))
    });
    paths.sort();
    (paths, failed)
}

// Preserve the file IDs stored by older ledgers across account changes.
#[cfg(windows)]
fn metadata(file: &File, meta: &fs::Metadata) -> io::Result<(String, f64)> {
    use std::os::windows::{fs::MetadataExt, io::AsRawHandle};
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION},
    };
    fn millis(t: u64) -> f64 {
        let unix = t.saturating_sub(116_444_736_000_000_000);
        (unix / 10_000_000) as f64 * 1000. + (unix % 10_000_000) as f64 / 10_000.
    }
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns this live handle, and info is valid for the entire call.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(io::Error::other)?;
    let ino = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    let birth = millis(meta.creation_time());
    let id = if ino != 0 && birth > 0. {
        format!("birth:{}:{}", ino as f64, birth)
    } else {
        format!("{}:{}", info.dwVolumeSerialNumber, ino as f64)
    };
    Ok((id, millis(meta.last_write_time())))
}
#[cfg(not(windows))]
fn metadata(_file: &File, meta: &fs::Metadata) -> io::Result<(String, f64)> {
    use std::os::unix::fs::MetadataExt;
    Ok((
        format!("{}:{}", meta.dev(), meta.ino()),
        meta.mtime() as f64 * 1000. + meta.mtime_nsec() as f64 / 1e6,
    ))
}

fn same_id(a: &str, b: &str, unchanged: bool) -> bool {
    if a == b {
        return true;
    }
    if let (Some((a_id, a_ms)), Some((b_id, b_ms))) = (a.rsplit_once(':'), b.rsplit_once(':')) {
        if a_id.starts_with("birth:") && a_id == b_id {
            return matches!((a_ms.parse::<f64>(),b_ms.parse::<f64>()),(Ok(x),Ok(y)) if (x-y).abs()<0.001);
        }
        // The old device:inode format did not preserve a creation time.
        if unchanged && !a_id.contains(':') && b_id.strip_prefix("birth:") == Some(a_ms) {
            return true;
        }
    }
    false
}

fn oversized() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "单条日志超过 32 MiB")
}

// The only accepted oversized record is a compaction. Retain its envelope
// without decoding the nested dialogue, including across escaped quotes and CRLF.
#[derive(Default)]
struct Envelope {
    bytes: Vec<u8>,
    close: Vec<u8>,
    quoted: bool,
    escape: bool,
}

impl Envelope {
    fn push(&mut self, part: &[u8]) -> io::Result<()> {
        for &c in part {
            let before = self.close.len();
            if self.quoted {
                if self.escape {
                    self.escape = false
                } else if c == b'\\' {
                    self.escape = true
                } else if c == b'"' {
                    self.quoted = false
                }
            } else {
                match c {
                    b'"' => self.quoted = true,
                    b'{' | b'[' => {
                        if before >= 4096 {
                            return Err(oversized());
                        }
                        self.close.push(if c == b'{' { b'}' } else { b']' });
                    }
                    b'}' | b']' if self.close.pop() != Some(c) => return Err(oversized()),
                    _ => {}
                }
            }
            if before <= 1 || self.close.len() <= 1 {
                if self.bytes.len() >= LIMIT {
                    return Err(oversized());
                }
                self.bytes.push(c)
            }
        }
        Ok(())
    }
    fn finish(self) -> io::Result<Vec<u8>> {
        if !self.close.is_empty() || self.quoted {
            return Err(oversized());
        }
        let v: Value = serde_json::from_slice(&self.bytes).map_err(|_| oversized())?;
        if v["type"] != "compacted" || !v["payload"].is_object() {
            return Err(oversized());
        }
        Ok(self.bytes)
    }
}

fn lines<R: Read>(
    input: R,
    mut offset: u64,
    mut visit: impl FnMut(&[u8]) -> Scan<()>,
) -> Scan<u64> {
    let mut rd = BufReader::with_capacity(CHUNK, input);
    let mut line = Vec::new();
    let mut envelope: Option<Envelope> = None;
    let mut len = 0;
    loop {
        let block = rd.fill_buf()?;
        if block.is_empty() {
            break;
        }
        let n = block
            .iter()
            .position(|&c| c == b'\n')
            .unwrap_or(block.len());
        let complete = n < block.len();
        let bytes = &block[..n];
        len += n as u64;
        if envelope.is_none()
            && line.len() + n
                > LIMIT + usize::from(bytes.last().or_else(|| line.last()) == Some(&b'\r'))
        {
            let mut compact = Envelope::default();
            compact.push(&line)?;
            line = Vec::new();
            envelope = Some(compact);
        }
        if let Some(e) = &mut envelope {
            e.push(bytes)?;
        } else {
            line.extend_from_slice(bytes);
        }
        rd.consume(n + usize::from(complete));
        if !complete {
            continue;
        }
        offset += len + 1;
        len = 0;
        if let Some(e) = envelope.take() {
            visit(&e.finish()?)?;
        } else {
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if !line.is_empty() {
                visit(&line)?;
            }
            line.clear();
        }
    }
    Ok(offset)
}

fn store(db: &Connection, file: &str, row: Row) -> rusqlite::Result<bool> {
    let tokens = row.tokens;
    let inserted=db.prepare_cached(
        "INSERT OR IGNORE INTO events(key,home,account,thread,parent,turn,time,model,tier,project,source,kind,
           input_tokens,cached_input_tokens,cache_write_input_tokens,output_tokens,reasoning_output_tokens,total_tokens)
           VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"
        )?.execute(params![row.key,row.home,row.account,row.thread,row.parent,row.turn,row.time,row.model,
            row.tier,row.project,row.source,row.kind,tokens.input_tokens,tokens.cached_input_tokens,
            tokens.cache_write_input_tokens,tokens.output_tokens,tokens.reasoning_output_tokens,tokens.total_tokens])?;
    db.prepare_cached("INSERT OR IGNORE INTO origins(file,key) VALUES (?,?)")?
        .execute(params![file, row.key])?;
    Ok(inserted != 0)
}

struct Checkpoint {
    home: String,
    inode: String,
    offset: i64,
    mtime: f64,
    size: i64,
    state: String,
}

// Keep only the timestamps required to skip historical checkpoints. Never
// retain a per-file JSON payload, token counters, model, or conversation text.
const HISTORY_LIMIT: usize = 4096;

struct Historical {
    home: String,
    inode: String,
    mtime: f64,
    size: u64,
    last_at: i64,
    captured_at: Option<i64>,
    seen: bool,
}

#[derive(Default)]
pub(super) struct History {
    files: HashMap<PathBuf, Historical>,
    #[cfg(test)]
    pub hits: usize,
}

impl History {
    pub fn finish(&mut self) {
        // Discard removed/renamed files and entries for hidden profiles.
        self.files
            .retain(|_, entry| std::mem::take(&mut entry.seen));
    }
}

pub(super) struct Observation {
    pub captured_at: Option<i64>,
    pub recent: Option<(String, i64, String)>,
    pub changed: bool,
}

// Only the latest quota per profile is needed. Its checkpoint lives in the
// same SQLite transaction, even when its file was skipped by the hot path.
pub(super) fn quota(db: &Connection, path: &Path) -> rusqlite::Result<(Value, Value)> {
    let raw: String = db
        .prepare_cached("SELECT state FROM files WHERE path=?")?
        .query_row(
            [path
                .to_str()
                .ok_or_else(|| rusqlite::Error::InvalidPath(path.into()))?],
            |r| r.get(0),
        )?;
    let state: State = serde_json::from_str(&raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok((state.quota, Value::String(state.account)))
}

#[cfg(windows)]
fn open_log(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
    // Inspect the opened object itself. This also avoids the extra per-file
    // path stat on Windows and cannot follow a replaced final symlink.
    File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
}

#[cfg(not(windows))]
fn open_log(path: &Path) -> io::Result<File> {
    if reparse(&fs::symlink_metadata(path)?) {
        return Err(io::Error::other("无效会话日志"));
    }
    File::open(path)
}

// A truncate-and-rewrite may retain the file ID and grow past the old size.
// Sample only complete, committed bytes. The writer is free to replace the
// unfinished line after offset. Two bounded reads suffice even for huge logs.
fn append_probe(file: &mut File, offset: u64) -> io::Result<String> {
    const WINDOW: usize = 2048;
    let mut bytes = [0u8; WINDOW * 2];
    let len = offset.min(bytes.len() as u64) as usize;
    file.seek(SeekFrom::Start(0))?;
    if offset > bytes.len() as u64 {
        file.read_exact(&mut bytes[..WINDOW])?;
        file.seek(SeekFrom::Start(offset - WINDOW as u64))?;
        file.read_exact(&mut bytes[WINDOW..])?;
    } else {
        file.read_exact(&mut bytes[..len])?;
    }
    Ok(super::parser::digest_bytes(&bytes[..len]))
}

pub(super) fn scan_file(
    db: &mut Transaction<'_>,
    path: &Path,
    home: &str,
    cutoff: i64,
    history: &mut History,
) -> Scan<Observation> {
    scan_file_while(db, path, home, cutoff, history, || true)
}

// The composer can leave a large conversation while we stream its history.
// Aborting the savepoint discards partial results and the associated offset.
pub(super) fn scan_file_while(
    db: &mut Transaction<'_>,
    path: &Path,
    home: &str,
    cutoff: i64,
    history: &mut History,
    mut active: impl FnMut() -> bool,
) -> Scan<Observation> {
    let mut file = open_log(path)?;
    let meta = file.metadata()?;
    if reparse(&meta) || !meta.is_file() {
        return Err("无效会话日志".into());
    }
    let (inode, mtime) = metadata(&file, &meta)?;
    let size = meta.len();
    let name = path.to_str().ok_or("无效会话路径")?;
    if let Some(prior) = history.files.get_mut(path) {
        if prior.home == home
            && prior.inode == inode
            && prior.size == size
            && prior.mtime == mtime
            && prior.last_at <= cutoff
        {
            prior.seen = true;
            #[cfg(test)]
            {
                history.hits += 1;
            }
            return Ok(Observation {
                captured_at: prior.captured_at,
                recent: None,
                changed: false,
            });
        }
        history.files.remove(path);
    }
    let mut observe = |state: State, changed| {
        let captured_at = state.quota["capturedAt"].as_i64();
        let recent = if state.last_at > cutoff {
            Some((state.thread, state.last_at, state.status))
        } else {
            if history.files.len() < HISTORY_LIMIT {
                history.files.insert(
                    path.to_path_buf(),
                    Historical {
                        home: home.to_owned(),
                        inode: inode.clone(),
                        mtime,
                        size,
                        last_at: state.last_at,
                        captured_at,
                        seen: true,
                    },
                );
            }
            None
        };
        Observation {
            captured_at,
            recent,
            changed,
        }
    };
    let zipped = name.ends_with(".zst");
    let checkpoint = db
        .prepare_cached("SELECT home,inode,offset,mtime,size,state FROM files WHERE path=?")?
        .query_row([name], |r| {
            Ok(Checkpoint {
                home: r.get(0)?,
                inode: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                offset: r.get(2)?,
                mtime: r.get::<_, Option<f64>>(3)?.unwrap_or_default(),
                size: r.get::<_, Option<i64>>(4)?.unwrap_or(-1),
                state: r.get(5)?,
            })
        })
        .optional()?;
    let mut offset = 0;
    let mut state = State::default();
    let mut replacing = false;
    if let Some(prior) = checkpoint {
        let unchanged = prior.size == size as i64 && (prior.mtime - mtime).abs() < 0.001;
        let valid = prior.home == home
            && (0..=prior.size).contains(&prior.offset)
            && same_id(&prior.inode, &inode, unchanged);
        replacing = true;
        if valid {
            if let Ok(saved) = serde_json::from_str::<State>(&prior.state) {
                if unchanged {
                    return Ok(observe(saved, false));
                }
                // Legacy checkpoints remain valid while unchanged. On first
                // growth without a probe, replay only this file in its savepoint.
                if !zipped
                    && (size as i64) > prior.size
                    && (prior.offset == 0
                        || (!saved.append_probe.is_empty()
                            && saved.append_probe == append_probe(&mut file, prior.offset as u64)?))
                {
                    state = saved;
                    offset = prior.offset as u64;
                    replacing = false;
                }
            }
        }
    }
    // Unchanged files never need a savepoint. Keep replacement, inserts and
    // offset updates atomic when a log really has changed.
    let part = db.savepoint()?;
    let db = &part;
    let mut changed = false;
    if replacing {
        // A copied or archived log may also own a request. Remove only sole-owner rows.
        changed = db.execute(
            "DELETE FROM events WHERE key IN (SELECT key FROM origins WHERE file=?1)
         AND NOT EXISTS(SELECT 1 FROM origins o WHERE o.key=events.key AND o.file<>?1)",
            [name],
        )? > 0;
        db.execute("DELETE FROM origins WHERE file=?", [name])?;
    }
    if size > 0 {
        file.seek(SeekFrom::Start(offset))?;
        let input = (&mut file).take(size - offset);
        let consume = |line: &[u8]| -> Scan<()> {
            if !active() {
                return Err(io::Error::from(io::ErrorKind::Interrupted).into());
            }
            if let Some(row) = state.parse(line, home) {
                changed |= store(db, name, row)?;
            }
            Ok(())
        };
        offset = if zipped {
            let decoder = zstd::stream::read::Decoder::new(input)?;
            lines(decoder, 0, consume)?;
            size
        } else {
            lines(input, offset, consume)?
        };
    }
    if !zipped && offset != 0 {
        state.append_probe = append_probe(&mut file, offset)?;
    }
    db.prepare_cached("INSERT OR REPLACE INTO files(path,home,inode,offset,state,mtime,size) VALUES (?,?,?,?,?,?,?)")?
        .execute(params![name,home,inode,offset as i64,serde_json::to_string(&state)?,mtime,size as i64])?;
    part.commit()?;
    Ok(observe(state, changed))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_unreadable_entry_keeps_the_error_and_visits_remaining_directories() {
        let dir = tempfile::tempdir().unwrap();
        let child = dir.path().join("readable");
        fs::create_dir(&child).unwrap();
        let log = child.join("turn.jsonl");
        fs::write(&log, "").unwrap();
        fs::write(child.join("not-a-log.txt"), "").unwrap();
        let denied = io::Error::from(io::ErrorKind::PermissionDenied);
        let entries = std::iter::once(Err(denied)).chain(fs::read_dir(dir.path()).unwrap());
        let mut files = vec![];
        let err = walk_entries(entries, &mut files).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(files, [log]);
    }

    #[test]
    fn preserves_partial_lines_and_skips_large_compacted_content() {
        let data = b"a\r\nb\nincomplete";
        let mut seen = Vec::new();
        let end = lines(&data[..], 10, |line| {
            seen.push(line[0]);
            Ok(())
        })
        .unwrap();
        assert_eq!(end, 15);
        assert_eq!(seen, b"ab");
        let mut e = Envelope::default();
        e.push(br#"{"payload":{"type":"response_item","items":["open \\"#)
            .unwrap();
        e.push(br#"","{}"]},"timestamp":"2026-01-01T00:00:00Z","type":"compacted"}"#)
            .unwrap();
        let v: Value = serde_json::from_slice(&e.finish().unwrap()).unwrap();
        assert_eq!(v["payload"], serde_json::json!({}));
        let mut e = Envelope::default();
        e.push(br#"{"type":"unknown","payload":{"type":"compacted"}}"#)
            .unwrap();
        assert!(e.finish().is_err());
    }
}
