//! Map of geotagged photos on OpenStreetMap tiles.
//!
//! The canvas in `ui::map` draws everything from data already in memory: tiles at
//! their screen rectangles, and each photo as its preview thumbnail. Zoom and pan
//! only change a `Viewport`, so they take effect at once. Tiles are fetched with
//! HTTPS (reqwest) and cached under `~/.cache/cosmic-gallery/osm/`, so each one is downloaded
//! once.

use crate::decode::Tile;
use crate::geo::LatLon;
use cosmic::iced::widget::image::Handle;
use std::collections::HashMap;
use std::path::PathBuf;

pub const TILE_PX: u32 = 256;
/// The highest zoom the view can reach. High enough that photos taken a few metres
/// apart separate, so every one can be clicked.
pub const MAX_ZOOM: u32 = 22;
/// The deepest zoom OpenStreetMap serves tiles for. Deeper views scale these tiles up.
pub const TILE_MAX_ZOOM: u32 = 19;
/// Padding around the photo extent for the initial fit, in pixels.
const PAD_PX: f64 = 48.0;
/// Photos closer than this on screen are grouped into one cluster, in pixels.
pub const CLUSTER_CELL_PX: f32 = 40.0;
/// OpenStreetMap asks for an identifying user agent on every request.
const USER_AGENT: &str = "COSMIC-Gallery/0.1 (local desktop photo viewer)";
pub const ATTRIBUTION: &str = "Map data © OpenStreetMap contributors";

/// A photo on the map: where it was taken, and its preview thumbnail if one is cached.
#[derive(Clone, Debug)]
pub struct MapPoint {
    pub path: PathBuf,
    pub is_video: bool,
    pub pos: LatLon,
    pub thumb: Option<Handle>,
}

/// Web Mercator position of a point, in fractional tile units at zoom `z`.
pub fn project(lat: f64, lon: f64, z: u32) -> (f64, f64) {
    let n = f64::from(1u32 << z);
    let x = (lon + 180.0) / 360.0 * n;
    let rad = lat.to_radians();
    let y = (1.0 - (rad.tan() + 1.0 / rad.cos()).ln() / std::f64::consts::PI) / 2.0 * n;
    (x, y)
}

/// What the map shows: a zoom level and the centre of the view, in world pixels at
/// that zoom (the world is `TILE_PX * 2^zoom` pixels on each side).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub zoom: u32,
    pub cx: f64,
    pub cy: f64,
}

fn world_px(zoom: u32) -> f64 {
    f64::from(TILE_PX) * f64::from(1u32 << zoom)
}

impl Viewport {
    /// Keeps the centre inside the world vertically. Horizontally the world wraps.
    fn clamped(self) -> Self {
        let world = world_px(self.zoom);
        Self {
            cy: self.cy.clamp(0.0, world),
            cx: self.cx.rem_euclid(world),
            ..self
        }
    }
}

/// The view that fits every point in `max_w × max_h`, centred on them.
pub fn initial(points: &[LatLon], max_w: u32, max_h: u32) -> Option<Viewport> {
    if points.is_empty() {
        return None;
    }
    let extent_at = |z: u32| {
        points
            .iter()
            .map(|p| project(p.lat, p.lon, z))
            .fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |acc, (x, y)| {
                (acc.0.min(x), acc.1.min(y), acc.2.max(x), acc.3.max(y))
            })
    };
    let pad_tiles = PAD_PX / f64::from(TILE_PX);
    let fits = |z: u32| {
        let (a, b, c, d) = extent_at(z);
        let w = (c + pad_tiles - (a - pad_tiles)) * f64::from(TILE_PX);
        let h = (d + pad_tiles - (b - pad_tiles)) * f64::from(TILE_PX);
        w <= f64::from(max_w) && h <= f64::from(max_h)
    };
    let zoom = (0..=TILE_MAX_ZOOM).rev().find(|&z| fits(z)).unwrap_or(0);
    let (a, b, c, d) = extent_at(zoom);
    let cx = (a + c) / 2.0 * f64::from(TILE_PX);
    let cy = (b + d) / 2.0 * f64::from(TILE_PX);
    Some(Viewport { zoom, cx, cy }.clamped())
}

/// One zoom step, keeping the point under the cursor (`px`, `py`, relative to the
/// map's top-left) where it is. Without a cursor, pass the centre of the map.
pub fn zoom_at(v: Viewport, px: f64, py: f64, w: f64, h: f64, zoom_in: bool) -> Viewport {
    let zoom = if zoom_in {
        (v.zoom + 1).min(MAX_ZOOM)
    } else {
        v.zoom.saturating_sub(1)
    };
    if zoom == v.zoom {
        return v;
    }
    let s = 2f64.powi(zoom as i32 - v.zoom as i32);
    let wx = v.cx - w / 2.0 + px;
    let wy = v.cy - h / 2.0 + py;
    Viewport {
        zoom,
        cx: wx * s - px + w / 2.0,
        cy: wy * s - py + h / 2.0,
    }
    .clamped()
}

/// Moves the view by a screen-space drag. Dragging right shows what is to the west.
pub fn panned(v: Viewport, dx: f64, dy: f64) -> Viewport {
    Viewport {
        cx: v.cx - dx,
        cy: v.cy - dy,
        ..v
    }
    .clamped()
}

/// The tile level to fetch for a view: the view's zoom, capped at what OpenStreetMap serves.
pub fn tile_level(zoom: u32) -> u32 {
    zoom.min(TILE_MAX_ZOOM)
}

/// One tile of one zoom level, placed on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileRect {
    pub zoom: u32,
    /// Tile column, wrapped into the level's range (the world wraps east to west).
    pub x: i64,
    /// Tile row.
    pub y: i64,
    /// Screen rectangle: left, top, width, height.
    pub rect: [f32; 4],
}

/// The tiles of level `zl` that overlap a `w × h` view at `v`, each placed at its
/// screen rectangle. Tiles from another level are drawn at this view's scale, so
/// they can stand in while the right level loads.
pub fn tiles_at(v: Viewport, w: f32, h: f32, zl: u32) -> Vec<TileRect> {
    if zl > TILE_MAX_ZOOM {
        return Vec::new();
    }
    let s = f64::from(TILE_PX) * 2f64.powi(v.zoom as i32 - zl as i32);
    let left = v.cx - f64::from(w) / 2.0;
    let top = v.cy - f64::from(h) / 2.0;
    let n = 1i64 << zl;
    let tx0 = (left / s).floor() as i64;
    let tx1 = ((left + f64::from(w)) / s).floor() as i64;
    let ty0 = (top / s).floor().max(0.0) as i64;
    let ty1 = ((top + f64::from(h)) / s).floor().min((n - 1) as f64) as i64;
    let mut out = Vec::new();
    for ty in ty0..=ty1 {
        for tx in tx0..=tx1 {
            out.push(TileRect {
                zoom: zl,
                x: tx.rem_euclid(n),
                y: ty,
                rect: [
                    (tx as f64 * s - left) as f32,
                    (ty as f64 * s - top) as f32,
                    s as f32,
                    s as f32,
                ],
            });
        }
    }
    out
}

/// Photos on screen that are close together, drawn as one.
#[derive(Clone, Debug, PartialEq)]
pub struct Cluster {
    /// Centre on screen, in the map's pixels.
    pub x: f32,
    pub y: f32,
    /// Indices into the photo list.
    pub members: Vec<usize>,
}

/// Groups the photos that fall on screen into clusters of nearby ones.
///
/// Grouping happens in world space at the current zoom, not on screen. So panning
/// never regroups photos, and a photo never hops between clusters as the map moves.
/// Each cluster is drawn at its first member's own position, so it stays put on the
/// map.
pub fn clusters(points: &[MapPoint], v: Viewport, w: f32, h: f32) -> Vec<Cluster> {
    let tile = f64::from(TILE_PX);
    let cell = f64::from(CLUSTER_CELL_PX);
    let mut cells: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, p) in points.iter().enumerate() {
        let (tx, ty) = project(p.pos.lat, p.pos.lon, v.zoom);
        let key = (
            ((tx * tile) / cell).floor() as i64,
            ((ty * tile) / cell).floor() as i64,
        );
        cells.entry(key).or_default().push(i);
    }
    let left = v.cx - f64::from(w) / 2.0;
    let top = v.cy - f64::from(h) / 2.0;
    let margin = f64::from(CLUSTER_CELL_PX);
    cells
        .into_values()
        .filter_map(|members| {
            let rep = *members.iter().min()?;
            let (tx, ty) = project(points[rep].pos.lat, points[rep].pos.lon, v.zoom);
            let x = tx * tile - left;
            let y = ty * tile - top;
            let on_screen = x >= -margin
                && y >= -margin
                && x <= f64::from(w) + margin
                && y <= f64::from(h) + margin;
            on_screen.then(|| Cluster {
                x: x as f32,
                y: y as f32,
                members,
            })
        })
        .collect()
}

fn tile_cache(z: u32, x: u32, y: u32) -> PathBuf {
    crate::cache::root()
        .join("osm")
        .join(z.to_string())
        .join(x.to_string())
        .join(format!("{y}.png"))
}

/// One shared HTTP client, so connections are reused between tiles.
fn http() -> Option<&'static reqwest::blocking::Client> {
    static CLIENT: std::sync::OnceLock<Option<reqwest::blocking::Client>> =
        std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::blocking::Client::builder()
                .user_agent(USER_AGENT)
                .timeout(std::time::Duration::from_secs(20))
                .build()
                .ok()
        })
        .as_ref()
}

/// A tile's PNG bytes, from the cache or from the OpenStreetMap server.
fn tile_bytes(z: u32, x: u32, y: u32) -> Option<Vec<u8>> {
    let cached = tile_cache(z, x, y);
    if let Ok(bytes) = std::fs::read(&cached) {
        return Some(bytes);
    }
    let url = format!("https://tile.openstreetmap.org/{z}/{x}/{y}.png");
    let response = http()?.get(&url).send().ok()?;
    if !response.status().is_success() {
        return None;
    }
    let bytes = response.bytes().ok()?.to_vec();
    if bytes.is_empty() {
        return None;
    }
    if let Some(dir) = cached.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&cached, &bytes);
    Some(bytes)
}

/// One decoded map tile, or `None` when it can't be fetched or decoded.
pub fn fetch_tile(z: u32, x: u32, y: u32) -> Option<Tile> {
    let bytes = tile_bytes(z, x, y)?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    Some(Tile {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ll(lat: f64, lon: f64) -> LatLon {
        LatLon::new(lat, lon).unwrap()
    }

    fn mp(lat: f64, lon: f64) -> MapPoint {
        MapPoint {
            path: PathBuf::from(format!("/x/{lat}-{lon}.jpg")),
            is_video: false,
            pos: ll(lat, lon),
            thumb: None,
        }
    }

    #[test]
    fn projection_matches_known_tiles() {
        let (x, y) = project(0.0, 0.0, 1);
        assert!((x - 1.0).abs() < 1e-9 && (y - 1.0).abs() < 1e-9);
        let (x, _) = project(51.5, 0.0, 0);
        assert!((x - 0.5).abs() < 1e-9);
    }

    #[test]
    fn initial_view_centres_on_a_single_point() {
        let berlin = ll(52.52, 13.405);
        let v = initial(&[berlin], 900, 600).unwrap();
        assert!(v.zoom > 0);
        let (x, y) = project(berlin.lat, berlin.lon, v.zoom);
        assert!((v.cx - x * f64::from(TILE_PX)).abs() < f64::from(TILE_PX) * 2.0);
        assert!((v.cy - y * f64::from(TILE_PX)).abs() < f64::from(TILE_PX) * 2.0);
    }

    #[test]
    fn spread_points_zoom_out_to_fit() {
        let berlin = ll(52.52, 13.405);
        let sydney = ll(-33.87, 151.21);
        let near = initial(&[berlin, ll(52.6, 13.5)], 900, 600).unwrap();
        let far = initial(&[berlin, sydney], 900, 600).unwrap();
        assert!(far.zoom < near.zoom);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_cursor() {
        let v = Viewport {
            zoom: 5,
            cx: 4000.0,
            cy: 3000.0,
        };
        let (w, h) = (800.0, 600.0);
        let (px, py) = (200.0, 150.0);
        let world_x = v.cx - w / 2.0 + px;
        let world_y = v.cy - h / 2.0 + py;
        let z = zoom_at(v, px, py, w, h, true);
        assert_eq!(z.zoom, 6);
        let s = 2.0;
        // The point now lies at the cursor's screen position.
        assert!((world_x * s - (z.cx - w / 2.0) - px).abs() < 1e-6);
        assert!((world_y * s - (z.cy - h / 2.0) - py).abs() < 1e-6);
    }

    #[test]
    fn zoom_is_limited_to_the_zoom_range() {
        let top = Viewport {
            zoom: MAX_ZOOM,
            cx: 0.0,
            cy: 0.0,
        };
        assert_eq!(zoom_at(top, 0.0, 0.0, 800.0, 600.0, true).zoom, MAX_ZOOM);
        let bottom = Viewport {
            zoom: 0,
            cx: 128.0,
            cy: 128.0,
        };
        assert_eq!(zoom_at(bottom, 0.0, 0.0, 800.0, 600.0, false).zoom, 0);
    }

    #[test]
    fn pan_wraps_east_west_and_clamps_north_south() {
        let v = Viewport {
            zoom: 2,
            cx: 100.0,
            cy: 100.0,
        };
        let world = world_px(2);
        let west = panned(v, 200.0, 0.0);
        assert!(
            (west.cx - world + 100.0).abs() < 1e-9,
            "wraps across the antimeridian"
        );
        assert!(panned(v, 0.0, 10_000.0).cy == 0.0);
        assert!((panned(v, 0.0, -10_000.0).cy - world).abs() < 1e-9);
    }

    #[test]
    fn tiles_at_the_current_level_are_256_px() {
        let v = Viewport {
            zoom: 4,
            cx: 2000.0,
            cy: 1500.0,
        };
        let tiles = tiles_at(v, 800.0, 600.0, 4);
        assert!(!tiles.is_empty());
        assert!(tiles
            .iter()
            .all(|t| t.rect[2] == 256.0 && t.rect[3] == 256.0));
        // The first tile lies at or left of the view edge, and covers it.
        let covers_left = tiles
            .iter()
            .any(|t| t.rect[0] <= 0.0 && t.rect[0] + t.rect[2] > 0.0);
        assert!(covers_left);
    }

    #[test]
    fn coarser_level_is_drawn_at_the_same_scale() {
        // A tile one level coarser covers twice the screen area.
        let v = Viewport {
            zoom: 4,
            cx: 2000.0,
            cy: 1500.0,
        };
        let coarse = tiles_at(v, 800.0, 600.0, 3);
        assert!(coarse.iter().all(|t| t.rect[2] == 512.0));
        let fine = tiles_at(v, 800.0, 600.0, 5);
        assert!(fine.iter().all(|t| t.rect[2] == 128.0));
    }

    #[test]
    fn tile_columns_wrap_at_the_antimeridian() {
        // At zoom 1 the world is 2 tiles wide. A view past the edge wraps to column 0.
        let v = Viewport {
            zoom: 1,
            cx: 10.0,
            cy: 256.0,
        };
        let tiles = tiles_at(v, 800.0, 400.0, 1);
        assert!(tiles.iter().all(|t| t.x == 0 || t.x == 1));
        assert!(tiles.iter().any(|t| t.x == 1));
    }

    #[test]
    fn nearby_photos_cluster_and_distant_ones_do_not() {
        let v = initial(&[ll(52.52, 13.405)], 900, 600).unwrap();
        let photos = vec![mp(52.52, 13.405), mp(52.52001, 13.40501), mp(48.85, 2.35)];
        let groups = clusters(&photos, v, 900.0, 600.0);
        assert!(groups.iter().any(|c| c.members.len() == 2));
        assert_eq!(
            groups.iter().map(|c| c.members.len()).sum::<usize>(),
            2,
            "Paris is off screen"
        );
    }

    #[test]
    fn zooms_past_the_tile_limit_and_serves_the_deepest_tiles() {
        let v = Viewport {
            zoom: MAX_ZOOM - 1,
            cx: 1000.0,
            cy: 1000.0,
        };
        let z = zoom_at(v, 400.0, 300.0, 800.0, 600.0, true);
        assert_eq!(z.zoom, MAX_ZOOM);
        assert_eq!(tile_level(z.zoom), TILE_MAX_ZOOM);
        // At the deepest level, a tile is scaled up to 2^(MAX - TILE_MAX) times its size.
        let tiles = tiles_at(z, 800.0, 600.0, TILE_MAX_ZOOM);
        assert!(!tiles.is_empty());
        assert!(tiles.iter().all(|t| t.rect[2] == 256.0 * 8.0));
    }

    #[test]
    fn panning_does_not_regroup_photos() {
        let v = initial(&[ll(52.52, 13.405)], 900, 600).unwrap();
        let photos: Vec<MapPoint> = (0..40)
            .map(|i| {
                mp(
                    52.52 + f64::from(i) * 0.000_05,
                    13.405 + f64::from(i) * 0.000_03,
                )
            })
            .collect();
        // Clusters keyed by their first member, which is their identity on screen.
        let by_rep = |v: Viewport| {
            clusters(&photos, v, 900.0, 600.0)
                .into_iter()
                .map(|c| {
                    let mut m = c.members;
                    m.sort();
                    (m[0], m)
                })
                .collect::<HashMap<usize, Vec<usize>>>()
        };
        let before = by_rep(v);
        for (dx, dy) in [(1.0, -1.0), (3.0, -3.0), (7.0, -7.0), (13.0, -13.0)] {
            let after = by_rep(panned(v, dx, dy));
            let mut shared = 0;
            for (rep, members) in &before {
                if let Some(other) = after.get(rep) {
                    shared += 1;
                    assert_eq!(members, other, "a pan of ({dx}, {dy}) regrouped photos");
                }
            }
            assert!(shared > 0, "no cluster stayed on screen to compare");
        }
    }

    #[test]
    fn empty_input_has_no_view() {
        assert!(initial(&[], 900, 600).is_none());
    }
}

#[cfg(test)]
mod network_tests {
    use super::*;

    /// Downloads one real OpenStreetMap tile over HTTPS. Needs internet; run with --ignored.
    #[test]
    #[ignore]
    fn downloads_a_real_tile() {
        let tile = fetch_tile(0, 0, 0).expect("tile 0/0/0 should download and decode");
        assert_eq!((tile.width, tile.height), (256, 256));
    }
}
