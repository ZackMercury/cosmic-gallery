//! iPhone aspect-ratio duplicates.
//!
//! An iPhone keeps an original `IMG_####` and, after a custom crop, a copy
//! `IMG_E####`. A pair is an original and a cropped copy with the same number,
//! extension and folder. Files without a partner are never duplicates.

use crate::media::MediaItem;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Which member of a pair to keep. The other member is removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    Full,
    Cropped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pair {
    pub full: PathBuf,
    pub cropped: PathBuf,
}

/// Pairing key: folder, lowercased extension, and the number after `IMG_`.
type Key = (PathBuf, String, String);

/// Returns `(is_cropped, number)` for names like `IMG_0550` or `IMG_E0550`.
fn iphone_name(path: &Path) -> Option<(bool, String)> {
    let stem = path.file_stem()?.to_str()?.to_ascii_uppercase();
    let rest = stem.strip_prefix("IMG_")?;
    let (cropped, digits) = match rest.strip_prefix('E') {
        Some(digits) => (true, digits),
        None => (false, rest),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((cropped, digits.to_string()))
}

/// Every original that has a cropped copy beside it. `items` is the whole
/// library, including files hidden from the grid.
pub fn pairs(items: &[MediaItem]) -> Vec<Pair> {
    let mut originals: HashMap<Key, PathBuf> = HashMap::new();
    let mut crops: HashMap<Key, PathBuf> = HashMap::new();
    for item in items {
        let Some((cropped, number)) = iphone_name(&item.path) else {
            continue;
        };
        let folder = item
            .path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let ext = item
            .path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let key = (folder, ext, number);
        if cropped {
            crops.insert(key, item.path.clone());
        } else {
            originals.insert(key, item.path.clone());
        }
    }
    let mut out: Vec<Pair> = originals
        .into_iter()
        .filter_map(|(key, full)| crops.remove(&key).map(|cropped| Pair { full, cropped }))
        .collect();
    out.sort_by(|a, b| a.full.cmp(&b.full));
    out
}

/// Files to remove for the chosen priority. Each pair loses only its other
/// member, so a pair with a single file contributes nothing.
pub fn to_delete(pairs: &[Pair], keep: Keep) -> Vec<PathBuf> {
    pairs
        .iter()
        .map(|p| match keep {
            Keep::Full => p.cropped.clone(),
            Keep::Cropped => p.full.clone(),
        })
        .collect()
}

/// Which copy of an identical group to keep: the one in the folder with more
/// media files, or the one in the folder with fewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyKeep {
    Larger,
    Smaller,
}

/// Groups of identical copies (same name, size and bytes, in different folders),
/// plus the number of media files in every folder, used to pick the copy to keep.
#[derive(Clone, Debug, Default)]
pub struct CopyScan {
    pub groups: Vec<Vec<PathBuf>>,
    pub folder_media: HashMap<PathBuf, usize>,
}

impl CopyScan {
    /// Copies beyond the one kept in each group.
    pub fn extra_copies(&self) -> usize {
        self.groups.iter().map(|g| g.len() - 1).sum()
    }
}

/// Media files in the folder of `path`.
fn folder_count(path: &Path, folder_media: &HashMap<PathBuf, usize>) -> usize {
    path.parent()
        .and_then(|d| folder_media.get(d).copied())
        .unwrap_or(0)
}

/// The copy to keep from a group. Ties go to the path that sorts first, so the choice is stable.
fn kept_in<'a>(
    group: &'a [PathBuf],
    folder_media: &HashMap<PathBuf, usize>,
    keep: CopyKeep,
) -> &'a PathBuf {
    group
        .iter()
        .min_by(|a, b| {
            let (ca, cb) = (folder_count(a, folder_media), folder_count(b, folder_media));
            let by_folder = match keep {
                CopyKeep::Larger => cb.cmp(&ca),
                CopyKeep::Smaller => ca.cmp(&cb),
            };
            by_folder.then_with(|| a.cmp(b))
        })
        .expect("copy groups are never empty")
}

/// Every copy that is not kept, for the chosen rule.
pub fn copies_to_remove(scan: &CopyScan, keep: CopyKeep) -> Vec<PathBuf> {
    scan.groups
        .iter()
        .flat_map(|group| {
            let kept = kept_in(group, &scan.folder_media, keep);
            group.iter().filter(move |p| *p != kept).cloned()
        })
        .collect()
}

/// The copies hidden when the filter is on: everything except the larger-folder copy.
pub fn hidden_copies(scan: &CopyScan) -> HashSet<PathBuf> {
    copies_to_remove(scan, CopyKeep::Larger)
        .into_iter()
        .collect()
}

/// Reads up to `buf.len()` bytes, returning fewer only at end of file.
fn fill(file: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        let k = file.read(&mut buf[n..])?;
        if k == 0 {
            break;
        }
        n += k;
    }
    Ok(n)
}

/// True when both files hold the same bytes. Reads in chunks, so large videos
/// are never loaded whole.
pub fn same_content(a: &Path, b: &Path) -> bool {
    let (Ok(mut fa), Ok(mut fb)) = (File::open(a), File::open(b)) else {
        return false;
    };
    let mut ba = vec![0u8; 1 << 20];
    let mut bb = vec![0u8; 1 << 20];
    loop {
        let (Ok(na), Ok(nb)) = (fill(&mut fa, &mut ba), fill(&mut fb, &mut bb)) else {
            return false;
        };
        if na != nb || ba[..na] != bb[..nb] {
            return false;
        }
        if na == 0 {
            return true;
        }
    }
}

/// Groups of identical copies among `files` (path and size). Files are first
/// bucketed by name and size, so only plausible matches are read.
pub fn find_copy_groups(files: &[(PathBuf, u64)]) -> Vec<Vec<PathBuf>> {
    let mut buckets: HashMap<(String, u64), Vec<PathBuf>> = HashMap::new();
    for (path, size) in files {
        let Some(name) = path.file_name() else {
            continue;
        };
        buckets
            .entry((name.to_string_lossy().into_owned(), *size))
            .or_default()
            .push(path.clone());
    }
    let mut out = Vec::new();
    for bucket in buckets.into_values() {
        if bucket.len() < 2 {
            continue;
        }
        let mut classes: Vec<Vec<PathBuf>> = Vec::new();
        for path in bucket {
            match classes.iter_mut().find(|c| same_content(&c[0], &path)) {
                Some(class) => class.push(path),
                None => classes.push(vec![path]),
            }
        }
        out.extend(classes.into_iter().filter(|c| c.len() > 1));
    }
    out.sort_by(|a, b| a[0].cmp(&b[0]));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str) -> MediaItem {
        MediaItem {
            path: PathBuf::from(path),
            is_video: false,
            mtime: 0,
            size: 0,
            wall: 0,
        }
    }

    fn library() -> Vec<MediaItem> {
        [
            "/a/IMG_0001.HEIC",
            "/a/IMG_E0001.HEIC", // pair with the line above
            "/a/IMG_0002.HEIC",  // original only
            "/a/IMG_E0003.HEIC", // cropped only
            "/a/IMG_E0004.MOV",  // extension differs from the original below
            "/a/IMG_0004.HEIC",
            "/b/IMG_0001.HEIC", // same number, other folder: not a pair
            "/a/Holiday.HEIC",  // not an iPhone name
        ]
        .into_iter()
        .map(item)
        .collect()
    }

    #[test]
    fn only_same_folder_extension_and_number_pair_up() {
        let found = pairs(&library());
        assert_eq!(
            found,
            vec![Pair {
                full: PathBuf::from("/a/IMG_0001.HEIC"),
                cropped: PathBuf::from("/a/IMG_E0001.HEIC"),
            }]
        );
    }

    #[test]
    fn keep_full_removes_only_the_cropped_member() {
        let found = pairs(&library());
        assert_eq!(
            to_delete(&found, Keep::Full),
            vec![PathBuf::from("/a/IMG_E0001.HEIC")]
        );
    }

    #[test]
    fn keep_cropped_removes_only_the_original() {
        let found = pairs(&library());
        assert_eq!(
            to_delete(&found, Keep::Cropped),
            vec![PathBuf::from("/a/IMG_0001.HEIC")]
        );
    }

    #[test]
    fn cropped_side_of_each_pair_is_the_hidden_one() {
        let cropped: Vec<PathBuf> = pairs(&library()).into_iter().map(|p| p.cropped).collect();
        assert_eq!(cropped, vec![PathBuf::from("/a/IMG_E0001.HEIC")]);
    }
}

#[cfg(test)]
mod copy_tests {
    use super::*;

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn sandbox(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("cg-copies-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn same_content_compares_bytes() {
        let root = sandbox("bytes");
        let a = write(&root.join("a"), "x.png", b"hello");
        let b = write(&root.join("b"), "x.png", b"hello");
        let c = write(&root.join("c"), "x.png", b"hellO");
        assert!(same_content(&a, &b));
        assert!(!same_content(&a, &c));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn groups_need_name_size_and_bytes() {
        let root = sandbox("groups");
        let a = write(&root.join("a"), "IMG_1.png", b"same");
        let b = write(&root.join("b"), "IMG_1.png", b"same");
        let _different_bytes = write(&root.join("c"), "IMG_1.png", b"diff");
        let _other_name = write(&root.join("d"), "IMG_2.png", b"same");
        let files: Vec<(PathBuf, u64)> = [a.clone(), b.clone(), _different_bytes, _other_name]
            .into_iter()
            .map(|p| (p.clone(), std::fs::metadata(&p).unwrap().len()))
            .collect();
        let groups = find_copy_groups(&files);
        assert_eq!(groups, vec![vec![a, b]]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn keep_rule_picks_folder_by_media_count() {
        let big = PathBuf::from("/x/big/IMG_1.png");
        let small = PathBuf::from("/x/small/IMG_1.png");
        let scan = CopyScan {
            groups: vec![vec![small.clone(), big.clone()]],
            folder_media: HashMap::from([
                (PathBuf::from("/x/big"), 685),
                (PathBuf::from("/x/small"), 70),
            ]),
        };
        assert_eq!(
            copies_to_remove(&scan, CopyKeep::Larger),
            vec![small.clone()]
        );
        assert_eq!(
            copies_to_remove(&scan, CopyKeep::Smaller),
            vec![big.clone()]
        );
        assert_eq!(hidden_copies(&scan), HashSet::from([small]));
        assert_eq!(scan.extra_copies(), 1);
    }
}
