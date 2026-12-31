//! Feature module.

use super::*;

impl App {
    /// Rebuilds the app lists from the desktop entries and the programs picked
    /// from disk, and the labels the Settings dropdown shows.
    pub(super) fn reload_apps(&mut self) {
        self.photo_apps = crate::apps::apps_for(false, &self.config.custom_apps);
        self.video_apps = crate::apps::apps_for(true, &self.config.custom_apps);
        self.photo_app_labels = self.photo_apps.iter().map(|a| a.name.clone()).collect();
    }

    /// Adds a program chosen from the filesystem (an AppImage or a portable app)
    /// to the app list and saves it. A program already in the list is reused.
    pub(super) fn remember_app(
        &mut self,
        path: &std::path::Path,
    ) -> Result<crate::apps::App, String> {
        if !path.is_file() {
            return Err(format!("{} is not an application.", path.display()));
        }
        if !crate::apps::is_executable(path) {
            return Err(format!(
                "{} is not executable. Mark it as executable first.",
                path.display()
            ));
        }
        let picked = crate::apps::custom_app(path);
        if !self
            .config
            .custom_apps
            .iter()
            .any(|c| c.path == picked.path)
        {
            self.config.custom_apps.push(picked.clone());
            config::save(&self.config);
            self.reload_apps();
        }
        Ok(crate::apps::App::from_custom(&picked))
    }

    /// Opens `file` with `app`, reporting a failure as a toast.
    pub(super) fn launch_app(
        &mut self,
        app: &crate::apps::App,
        file: &std::path::Path,
    ) -> Task<Message> {
        match crate::apps::launch(app, file) {
            Ok(()) => Task::none(),
            Err(error) => self.push_toast(format!("Could not open the file: {error}")),
        }
    }

    /// The picker's answer for a first photo: saves the app as the default and
    /// opens the photo that was waiting.
    pub(super) fn use_photo_app(&mut self, app: crate::apps::App) -> Task<Message> {
        let Some(AppPicker::Default(path)) = self.take_app_picker() else {
            return Task::none();
        };
        self.config.photo_app = Some(app.id.clone());
        config::save(&self.config);
        self.launch_app(&app, &path)
    }

    /// Opens the PIN dialog on `step`, with the PIN field focused so a PIN can be
    /// typed straight away.
    pub(super) fn open_pin_dialog(&mut self, step: pin::Step) -> Task<Message> {
        self.set_pin(pin::Dialog::new(step));
        cosmic::iced::widget::operation::focus(cosmic::widget::Id::new(ui::pin::INPUT_ID))
    }

    /// Handles the PIN dialog's primary button for the current step.
    pub(super) fn submit_pin(&mut self) -> Task<Message> {
        let Some(d) = self.dialog.pin().cloned() else {
            return Task::none();
        };
        match d.step {
            pin::Step::SetNew | pin::Step::ChangeNew => {
                if !pin::is_valid(&d.entry) {
                    return self.pin_error("Use 4 to 12 digits.");
                }
                if d.entry != d.confirm {
                    return self.pin_error("The two PINs don't match.");
                }
                self.config.pin = Some(pin::make_record(&d.entry));
                config::save(&self.config);
                self.close_pin();
                self.push_toast("PIN saved".to_string())
            }
            pin::Step::ChangeVerify => {
                let ok = self
                    .config
                    .pin
                    .as_ref()
                    .is_some_and(|r| pin::verify(r, &d.entry));
                if !ok {
                    return self.pin_error("Wrong PIN.");
                }
                self.open_pin_dialog(pin::Step::ChangeNew)
            }
            pin::Step::Unlock(unlock) => {
                let ok = self
                    .config
                    .pin
                    .as_ref()
                    .is_some_and(|r| pin::verify(r, &d.entry));
                if !ok {
                    return self.pin_error("Wrong PIN.");
                }
                self.close_pin();
                self.run_unlock(unlock)
            }
        }
    }

    /// Keeps the dialog open with an error, clears the entries for another try,
    /// and puts the focus back on the PIN field.
    pub(super) fn pin_error(&mut self, text: &str) -> Task<Message> {
        if let Some(d) = self.dialog.pin_mut() {
            d.error = Some(text.to_string());
            d.entry.clear();
            d.confirm.clear();
        }
        cosmic::iced::widget::operation::focus(cosmic::widget::Id::new(ui::pin::INPUT_ID))
    }

    /// Runs the action that the PIN guarded, after the PIN was accepted.
    pub(super) fn run_unlock(&mut self, unlock: pin::Unlock) -> Task<Message> {
        match unlock {
            pin::Unlock::Open(path) => {
                if media::is_video(&path) {
                    cosmic::task::message(Message::OpenVideo(path))
                } else {
                    cosmic::task::message(Message::OpenImage(path))
                }
            }
            pin::Unlock::OpenWith(path) => {
                self.set_app_picker(AppPicker::OpenWith(path));
                Task::none()
            }
            pin::Unlock::Copy { path, chat } => {
                match self.library.items.iter().position(|item| item.path == path) {
                    Some(index) => self.start_copy(index, chat),
                    None => self.push_toast("That file is no longer in the library".to_string()),
                }
            }
            pin::Unlock::Tab => self.show_tab(Tab::Censored),
            pin::Unlock::Uncensor(path) => {
                self.config.censored.retain(|p| p != &path);
                config::save(&self.config);
                self.blurred.remove(&path);
                if self.active_tab == Tab::Censored {
                    self.refresh_items()
                } else {
                    // Still in Recents: the item keeps its slot, just show its
                    // real tile again without touching the scroll position.
                    self.refresh_loads()
                }
            }
        }
    }
}
