//! Append-only label store (`labels.jsonl`).

use super::locations::labels_path;
use crate::config::SearchEngine;
use crate::media::MediaItem;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};

// Label store

fn default_video_policy() -> String {
    "first".to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct LabelRecord {
    pub(super) path: String,
    pub(super) mtime: i64,
    pub(super) size: u64,
    pub(super) engine: SearchEngine,
    pub(super) tags: Vec<String>,
    /// Video frame sampling policy used for this record. Older records without
    /// the field are treated as the single-frame default.
    #[serde(default = "default_video_policy")]
    pub(super) video_policy: String,
}

/// One file's tags for the active search engine, as loaded for search filtering.
#[derive(Clone, Debug)]
pub struct LabelEntry {
    pub mtime: i64,
    pub size: u64,
    pub tags: Vec<String>,
}

/// Reads complete label records added at or after byte `offset`. Returns the
/// entries for `engine` keyed by path, and the byte offset after the last
/// complete line. Only complete lines are consumed, so a partial trailing write
/// is retried on the next call.
pub fn read_label_entries(engine: SearchEngine, offset: u64) -> (HashMap<String, LabelEntry>, u64) {
    let path = labels_path();
    let Ok(mut file) = File::open(&path) else {
        return (HashMap::new(), offset);
    };
    if file.seek(SeekFrom::Start(offset)).is_err() {
        return (HashMap::new(), offset);
    }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() {
        return (HashMap::new(), offset);
    }
    let complete_len = bytes
        .iter()
        .rposition(|&b| b == b'\n')
        .map(|i| i + 1)
        .unwrap_or(0);
    if complete_len == 0 {
        return (HashMap::new(), offset);
    }
    let text = String::from_utf8_lossy(&bytes[..complete_len]);
    let mut map = HashMap::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if let Ok(record) = serde_json::from_str::<LabelRecord>(line) {
            if record.engine == engine {
                let tags = record
                    .tags
                    .into_iter()
                    .map(|tag| tag.to_lowercase())
                    .collect();
                map.insert(
                    record.path,
                    LabelEntry {
                        mtime: record.mtime,
                        size: record.size,
                        tags,
                    },
                );
            }
        }
    }
    (map, offset + complete_len as u64)
}

/// Labels already stored for `engine`: path -> (mtime, size, video policy) of
/// the record, so an edited file or a changed video sampling policy is labeled
/// again.
pub(super) fn labeled_files(engine: SearchEngine) -> HashMap<String, (i64, u64, String)> {
    let mut map = HashMap::new();
    let Ok(file) = File::open(labels_path()) else {
        return map;
    };
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        if line.trim().is_empty() {
            continue;
        }
        if let Ok(record) = serde_json::from_str::<LabelRecord>(&line) {
            if record.engine == engine {
                map.insert(
                    record.path,
                    (record.mtime, record.size, record.video_policy),
                );
            }
        }
    }
    map
}

pub(super) fn append_record(
    writer: &mut BufWriter<File>,
    record: &LabelRecord,
) -> Result<(), String> {
    serde_json::to_writer(&mut *writer, record).map_err(|e| e.to_string())?;
    writer.write_all(b"\n").map_err(|e| e.to_string())?;
    writer.flush().map_err(|e| e.to_string())
}

/// Updates the mtime/size of existing label records for stamped items. A
/// timestamp rewrite changes the file's mtime; without this the stored tags
/// would no longer match the file and its labels would disappear from search.
pub fn update_label_times(items: &[MediaItem]) -> Result<(), String> {
    if items.is_empty() {
        return Ok(());
    }
    let path = labels_path();
    let Ok(text) = fs::read_to_string(&path) else {
        return Ok(());
    };
    let updates: HashMap<String, (i64, u64)> = items
        .iter()
        .map(|item| {
            (
                item.path.to_string_lossy().to_string(),
                (item.mtime, item.size),
            )
        })
        .collect();
    let mut out = String::new();
    let mut changed = false;
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<LabelRecord>(line) {
            Ok(mut record) => {
                if let Some((mtime, size)) = updates.get(&record.path) {
                    if record.mtime != *mtime || record.size != *size {
                        record.mtime = *mtime;
                        record.size = *size;
                        changed = true;
                    }
                }
                out.push_str(&serde_json::to_string(&record).map_err(|e| e.to_string())?);
                out.push('\n');
            }
            Err(_) => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    if !changed {
        return Ok(());
    }
    let tmp = path.with_extension("jsonl.tmp");
    fs::write(&tmp, out).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}

/// Removes every stored label record for `engine`, preserving them for other
/// engines. Returns how many records were removed.
pub fn clear_labels(engine: SearchEngine) -> Result<usize, String> {
    let path = labels_path();
    let Ok(text) = fs::read_to_string(&path) else {
        return Ok(0);
    };
    let mut kept = String::new();
    let mut removed = 0usize;
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<LabelRecord>(line) {
            Ok(record) if record.engine == engine => removed += 1,
            _ => {
                kept.push_str(line);
                kept.push('\n');
            }
        }
    }
    let tmp = path.with_extension("jsonl.tmp");
    fs::write(&tmp, kept).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(removed)
}
