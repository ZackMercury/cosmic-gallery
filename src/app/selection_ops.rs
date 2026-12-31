//! Feature module.

use super::*;

impl App {
    /// Opens a photo with the saved app. With none saved (or it's uninstalled), asks
    /// once through the picker, which can also pick any executable from disk.
    pub(super) fn open_photo(&mut self, path: PathBuf) -> Task<Message> {
        let saved = self.config.photo_app.clone();
        let chosen = saved.and_then(|id| self.photo_apps.iter().find(|a| a.id == id).cloned());
        match chosen {
            Some(app) => self.launch_app(&app, &path),
            None => {
                self.set_app_picker(AppPicker::Default(path));
                Task::none()
            }
        }
    }

    /// Enters select mode with only `index` selected. Called when a long press
    /// on a tile completes; the pointer is still down, so dragging on checks
    /// more tiles.
    pub(super) fn begin_select_mode(&mut self, index: usize) {
        self.selection.select_mode = true;
        self.selection.selected.clear();
        self.selection.selected.insert(index);
        // The pointer is still down on a now-checked tile, so dragging on selects.
        self.selection.stroke = Some(true);
    }

    /// Leaves select mode and clears the selection.
    pub(super) fn exit_select_mode(&mut self) {
        self.selection.select_mode = false;
        self.selection.selected.clear();
        self.selection.stroke = None;
        self.selection.press = None;
    }

    /// Checks or unchecks one tile in select mode.
    pub(super) fn toggle_selected(&mut self, index: usize) {
        if !self.selection.selected.remove(&index) {
            self.selection.selected.insert(index);
        }
    }

    /// Checks (`selects` true) or unchecks one tile in select mode.
    pub(super) fn set_selected(&mut self, index: usize, selects: bool) {
        if selects {
            self.selection.selected.insert(index);
        } else {
            self.selection.selected.remove(&index);
        }
    }

    /// Paths of the selected items, in grid order.
    pub(super) fn selected_paths(&self) -> Vec<PathBuf> {
        let mut indices: Vec<usize> = self.selection.selected.iter().copied().collect();
        indices.sort_unstable();
        indices
            .into_iter()
            .filter_map(|index| self.library.items.get(index))
            .map(|item| item.path.clone())
            .collect()
    }

    /// Converts a tile on the blocking pool, then hands the result to
    /// `CopyFinished`, which puts it on the clipboard. `chat` picks the
    /// chat variant over the file variant.
    pub(super) fn start_copy(&mut self, index: usize, chat: bool) -> Task<Message> {
        let Some(item) = self.library.items.get(index).cloned() else {
            return Task::none();
        };
        let toast = self.push_toast("Preparing copy…".to_string());
        let work = cosmic::task::future(async move {
            let result = tokio::task::spawn_blocking(move || {
                if chat {
                    clip::chat_copy(&item)
                } else {
                    clip::file_copy(&item)
                }
            })
            .await
            .unwrap_or_else(|_| Err("copy task failed".to_string()));
            Message::CopyFinished(result)
        });
        cosmic::task::batch(vec![toast, work])
    }

    /// Opens the tile menu as a popup anchored at the window cursor. The
    /// position comes from the raw cursor stream, so scrolling doesn't move it.
    pub(super) fn open_menu(&mut self, index: usize) -> Task<Message> {
        let (Some(parent), Some(item)) =
            (self.core.main_window_id(), self.library.items.get(index))
        else {
            return Task::none();
        };
        self.selection.press = None;
        let is_video = item.is_video;
        let censored = self.is_censored(&item.path);
        let favourite = self.is_favourite(&item.path);
        let (x, y) = CURSOR.lock().map(|c| *c).unwrap_or((0.0, 0.0));
        let close = self.close_menu();
        let id = iced::window::Id::unique();
        self.menu_popup = Some(id);

        let positioner = SctkPositioner {
            size: Some((context::MENU_W as u32, context::MENU_H as u32)),
            anchor_rect: iced::Rectangle {
                x: x as i32,
                y: y as i32,
                width: 1,
                height: 1,
            },
            anchor: Anchor::None,
            gravity: Gravity::BottomRight,
            reactive: true,
            ..Default::default()
        };
        let open = cosmic::surface::action::simple_popup(
            || LiveSettings::default(),
            move || SctkPopupSettings {
                parent,
                id,
                positioner: positioner.clone(),
                parent_size: None,
                grab: true,
                close_with_children: false,
                input_zone: None,
            },
            Some(move || {
                context::menu_content(index, is_video, censored, favourite).map(cosmic::Action::App)
            }),
        );
        cosmic::task::batch(vec![
            close,
            cosmic::task::message(cosmic::Action::Cosmic(cosmic::app::Action::Surface(open))),
        ])
    }

    /// Closes the tile menu if one is open.
    pub(super) fn close_menu(&mut self) -> Task<Message> {
        match self.menu_popup.take() {
            Some(id) => cosmic::task::message(cosmic::Action::Cosmic(
                cosmic::app::Action::Surface(cosmic::surface::action::destroy_popup(id)),
            )),
            None => Task::none(),
        }
    }

    /// Opens the PIN prompt before a censored file is copied.
    pub(super) fn ask_copy_unlock(&mut self, index: usize, chat: bool) -> Task<Message> {
        let close = self.close_menu();
        let task = match self.library.items.get(index) {
            Some(item) => {
                let path = item.path.clone();
                self.open_pin_dialog(pin::Step::Unlock(pin::Unlock::Copy { path, chat }))
            }
            None => Task::none(),
        };
        cosmic::task::batch(vec![close, task])
    }
}
