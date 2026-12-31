//! Feature module.

use super::*;

impl App {
    /// Builds the map of every photo with a location. Censored files are left out.
    pub(super) fn start_map(&mut self) -> Task<Message> {
        // One read at a time: a second visit while reading just keeps waiting for it.
        if matches!(self.map.state, MapState::Loading) {
            return Task::none();
        }
        self.map.state = MapState::Loading;
        self.map.geo_progress = Arc::new(geo::Progress::default());
        let progress = Arc::clone(&self.map.geo_progress);
        let items: Vec<MediaItem> = self
            .library
            .all
            .iter()
            .filter(|item| !self.is_censored(&item.path))
            .cloned()
            .collect();
        cosmic::task::future(async move {
            let result = tokio::task::spawn_blocking(move || -> Result<MapData, String> {
                let by_path: HashMap<PathBuf, MediaItem> =
                    items.iter().map(|i| (i.path.clone(), i.clone())).collect();
                let points: Vec<map::MapPoint> = geo::locations(&items, &progress)
                    .into_iter()
                    .filter_map(|(path, pos)| {
                        let item = by_path.get(&path)?;
                        // The 50 px preview is shown as the photo's marker, when it is cached.
                        let thumb = crate::cache::read_tiny(&crate::cache::tiny_path(
                            &path, item.mtime, item.size,
                        ))
                        .map(|t| Handle::from_rgba(t.width, t.height, t.rgba));
                        Some(map::MapPoint {
                            path,
                            is_video: item.is_video,
                            pos,
                            thumb,
                        })
                    })
                    .collect();
                if points.is_empty() {
                    return Err("None of the photos have a location.".to_string());
                }
                Ok(MapData { points })
            })
            .await
            .unwrap_or_else(|_| Err("The map task failed.".to_string()));
            Message::MapReady(result)
        })
    }
}
