//! Virtual layout for the gallery: month headers and rows of square tiles.
//!
//! The whole library becomes a flat list of entries with known heights.
//! Only entries near the scroll position are built as widgets. Spacers above
//! and below keep the scrollbar proportional to the full library.
//!
//! Heights are `f64` because a large library's total height can exceed what
//! `f32` represents to the pixel.

use crate::calendar;
use crate::media::MediaItem;
use std::ops::Range;

/// Tile edge in logical pixels.
pub const TILE: f64 = 200.0;
/// Height of a month heading.
pub const HEADER_H: f64 = 56.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    /// Month heading, for example `January 2026`.
    Header(String),
    /// Items `start..end` (indices into the sorted library).
    Row { start: usize, end: usize },
}

#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub entries: Vec<Entry>,
    /// Top y of each entry.
    tops: Vec<f64>,
    total: f64,
}

/// A half-open range of item indices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn contains(&self, i: usize) -> bool {
        (self.start..self.end).contains(&i)
    }

    pub fn iter(&self) -> Range<usize> {
        self.start..self.end
    }
}

/// Number of tile columns that fit in `width` logical pixels.
pub fn columns_for(width: f64, tile: f64, gap: f64) -> usize {
    (((width + gap) / (tile + gap)).floor() as usize).max(1)
}

impl Layout {
    /// Builds the layout for items already sorted newest first. Each month
    /// gets a heading, and its items fill rows of `cols` tiles. A row never
    /// spans two months.
    pub fn build(items: &[MediaItem], cols: usize, tile: f64, gap: f64) -> Self {
        let cols = cols.max(1);
        let row_h = tile + gap;
        let mut entries = Vec::new();
        let mut tops = Vec::new();
        let mut y = 0.0f64;
        let mut i = 0;
        while i < items.len() {
            let key = calendar::month_key(items[i].wall);
            let mut j = i + 1;
            while j < items.len() && calendar::month_key(items[j].wall) == key {
                j += 1;
            }
            tops.push(y);
            entries.push(Entry::Header(calendar::month_label(key)));
            y += HEADER_H;
            let mut s = i;
            while s < j {
                let e = (s + cols).min(j);
                tops.push(y);
                entries.push(Entry::Row { start: s, end: e });
                y += row_h;
                s = e;
            }
            i = j;
        }
        Self {
            entries,
            tops,
            total: y,
        }
    }

    /// Entries intersecting `[top, top + height)`, as an index range.
    pub fn entries_in(&self, top: f64, height: f64) -> Range<usize> {
        let n = self.entries.len();
        if n == 0 {
            return 0..0;
        }
        let bottom = top + height.max(0.0);
        // Last entry starting at or above `top` (entry containing `top`).
        let first = self
            .tops
            .partition_point(|&t| t <= top)
            .saturating_sub(1)
            .min(n - 1);
        let end = self
            .tops
            .partition_point(|&t| t < bottom)
            .clamp(first + 1, n);
        first..end
    }

    /// Total height of the layout in logical pixels.
    pub fn total(&self) -> f64 {
        self.total
    }

    /// Top y of the row that holds item `index`, if any.
    pub fn top_of_item(&self, index: usize) -> Option<f64> {
        self.entries
            .iter()
            .enumerate()
            .find_map(|(k, entry)| match *entry {
                Entry::Row { start, end } if (start..end).contains(&index) => Some(self.tops[k]),
                _ => None,
            })
    }

    /// Space above entry `first` in the rendered window.
    pub fn top_spacer(&self, first: usize) -> f64 {
        self.tops.get(first).copied().unwrap_or(self.total)
    }

    /// Space below the rendered entries, which end before entry `end`.
    pub fn bottom_spacer(&self, end: usize) -> f64 {
        if end < self.tops.len() {
            self.total - self.tops[end]
        } else {
            0.0
        }
    }

    /// Items in the rows intersecting `[top, top + height)`.
    pub fn items_in(&self, top: f64, height: f64) -> Span {
        let mut span: Option<Span> = None;
        for entry in &self.entries[self.entries_in(top, height)] {
            if let Entry::Row { start, end } = *entry {
                span = Some(match span {
                    None => Span { start, end },
                    Some(s) => Span {
                        start: s.start.min(start),
                        end: s.end.max(end),
                    },
                });
            }
        }
        span.unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Row height at the default tile size.
    const GAP: f64 = 16.0;
    const ROW_H: f64 = TILE + GAP;
    use crate::calendar::wall_from_parts;
    use std::path::PathBuf;

    fn item(wall: i64) -> MediaItem {
        MediaItem {
            path: PathBuf::from(format!("/m/{wall}")),
            is_video: false,
            mtime: 0,
            size: 0,
            wall,
        }
    }

    /// 7 items in January 2026 (newest first), then 2 in December 2025.
    fn sample() -> Vec<MediaItem> {
        let jan = |d| item(wall_from_parts(2026, 1, d, 12, 0, 0));
        let dec = |d| item(wall_from_parts(2025, 12, d, 12, 0, 0));
        vec![
            jan(9),
            jan(8),
            jan(7),
            jan(6),
            jan(5),
            jan(4),
            jan(3),
            dec(2),
            dec(1),
        ]
    }

    #[test]
    fn groups_by_month_with_headers() {
        let layout = Layout::build(&sample(), 3, TILE, GAP);
        assert_eq!(layout.entries[0], Entry::Header("January 2026".into()));
        assert_eq!(layout.entries[1], Entry::Row { start: 0, end: 3 });
        assert_eq!(layout.entries[2], Entry::Row { start: 3, end: 6 });
        assert_eq!(layout.entries[3], Entry::Row { start: 6, end: 7 });
        assert_eq!(layout.entries[4], Entry::Header("December 2025".into()));
        assert_eq!(layout.entries[5], Entry::Row { start: 7, end: 9 });
        assert_eq!(layout.entries.len(), 6);
        assert!((layout.total - (2.0 * HEADER_H + 4.0 * ROW_H)).abs() < 1e-9);
    }

    #[test]
    fn visible_window_selects_rows_under_viewport() {
        let layout = Layout::build(&sample(), 3, TILE, GAP);
        // Viewport covering only the first January row.
        let span = layout.items_in(HEADER_H, ROW_H - 1.0);
        assert_eq!(span, Span { start: 0, end: 3 });
        // Viewport starting inside the header still reports the rows after it.
        let span = layout.items_in(0.0, HEADER_H + ROW_H + 1.0);
        assert_eq!(span, Span { start: 0, end: 6 });
        // Whole library.
        let all = layout.items_in(0.0, layout.total);
        assert_eq!(all, Span { start: 0, end: 9 });
    }

    #[test]
    fn spacers_reconstruct_total_height() {
        let layout = Layout::build(&sample(), 3, TILE, GAP);
        let range = layout.entries_in(HEADER_H + 10.0, 2.0 * ROW_H);
        let rendered =
            layout.total - layout.top_spacer(range.start) - layout.bottom_spacer(range.end);
        let top = layout.top_spacer(range.start);
        assert!(top <= HEADER_H + 10.0);
        assert!(rendered > 0.0);
        assert!(layout.bottom_spacer(range.end) >= 0.0);
    }

    #[test]
    fn empty_library_has_no_entries() {
        let layout = Layout::build(&[], 4, TILE, GAP);
        assert!(layout.entries.is_empty());
        assert_eq!(layout.entries_in(0.0, 800.0), 0..0);
        assert_eq!(layout.items_in(0.0, 800.0), Span::default());
    }

    #[test]
    fn top_of_item_finds_its_row() {
        let layout = Layout::build(&sample(), 3, TILE, GAP);
        assert_eq!(layout.top_of_item(0), Some(HEADER_H));
        assert_eq!(layout.top_of_item(9999), None);
    }

    #[test]
    fn smaller_gap_fits_more_columns() {
        assert_eq!(columns_for(1010.0, TILE, 1.0), 5);
        assert_eq!(columns_for(1010.0, TILE, GAP), 4);
    }

    #[test]
    fn column_count_from_width() {
        assert_eq!(columns_for(10.0, TILE, GAP), 1);
        assert_eq!(columns_for(1100.0, TILE, GAP), 5);
        assert_eq!(columns_for(1200.0, TILE, GAP), 5);
    }
}
