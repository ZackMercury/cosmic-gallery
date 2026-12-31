//! Settings dialog, rendered through `Application::dialog()`.
//!
//! Edits go to the `draft_*` fields of `App`. Save applies them; Cancel discards them.

use crate::app::App;
use crate::config::{LabelRunState, SearchEngine, ThemePref, VideoLabelMode};
use crate::labeling;
use crate::message::Message;
use cosmic::iced::alignment::Vertical;
use cosmic::iced::Length;
use cosmic::widget::{self, button, dialog, icon, text_input};
use cosmic::Element;
use std::path::PathBuf;

/// Width of the folder field.
const FIELD_WIDTH: f32 = 420.0;

/// Theme choices in dropdown order. Labels and values stay in step.
pub const THEMES: [ThemePref; 3] = [ThemePref::MatchDesktop, ThemePref::Dark, ThemePref::Light];
pub const THEME_LABELS: [&str; 3] = ["Match desktop", "Dark", "Light"];

/// Search engine choices in dropdown order. Labels and values stay in step.
pub const SEARCH_ENGINES: [SearchEngine; 3] = [
    SearchEngine::None,
    SearchEngine::WaifuDiffusion,
    SearchEngine::Gemma4B,
];
pub const SEARCH_LABELS: [&str; 3] = ["None", "Local WaifuDiffusion tagger", "Local Gemma 4B"];

/// Video labeling modes in dropdown order.
pub const VIDEO_MODES: [VideoLabelMode; 2] =
    [VideoLabelMode::FirstFrame, VideoLabelMode::SampleFrames];
pub const VIDEO_MODE_LABELS: [&str; 2] = [
    "First frame (1 second in)",
    "Sample frames and combine tags",
];

fn format_bytes(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = MB * 1024.0;
    if bytes as f64 >= GB {
        format!("{:.1} GB", bytes as f64 / GB)
    } else {
        format!("{:.0} MB", bytes as f64 / MB)
    }
}

/// One folder list with its typed-path field and chooser. The scanned list and the
/// excluded list both use this, so they look and behave the same.
fn folder_block<'a>(
    list: &'a [PathBuf],
    input: &'a str,
    empty: &'static str,
    remove: fn(usize) -> Message,
    on_input: fn(String) -> Message,
    on_add: Message,
    on_pick: Message,
    extra: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let folders: Element<'_, Message> = if list.is_empty() {
        widget::text::body(empty).into()
    } else {
        let rows: Vec<Element<'_, Message>> = list
            .iter()
            .enumerate()
            .map(|(i, path)| {
                let items: Vec<Element<'_, Message>> = vec![
                    widget::text::body(path.display().to_string()).into(),
                    widget::space::horizontal().width(Length::Fill).into(),
                    button::icon(icon::from_name("window-close-symbolic"))
                        .on_press(remove(i))
                        .into(),
                ];
                widget::row::with_children(items)
                    .spacing(8.0)
                    .align_y(Vertical::Center)
                    .into()
            })
            .collect();
        widget::column::with_children(rows).spacing(6.0).into()
    };

    let typed = input.trim();
    let add_button: Element<'_, Message> = button::standard("Add")
        .on_press_maybe((!typed.is_empty()).then_some(on_add))
        .into();
    let input_row: Element<'_, Message> = widget::row::with_children(vec![
        text_input::text_input("/path/to/folder", input)
            .on_input(on_input)
            .width(Length::Fixed(FIELD_WIDTH))
            .into(),
        add_button,
    ])
    .spacing(8.0)
    .into();

    let mut actions: Vec<Element<'_, Message>> =
        vec![button::standard("Choose folder…").on_press(on_pick).into()];
    actions.extend(extra);
    let action_row: Element<'_, Message> = widget::row::with_children(actions).spacing(8.0).into();

    widget::column::with_children(vec![folders, input_row, action_row])
        .spacing(12.0)
        .into()
}

pub fn view(app: &App) -> Element<'_, Message> {
    let scanned = folder_block(
        &app.settings.draft.locations,
        app.settings.draft.location_input.as_str(),
        "No folders selected.",
        Message::RemoveLocation,
        Message::SettingsInput,
        Message::AddTypedLocation,
        Message::PickFolder,
        vec![button::standard("Rescan").on_press(Message::Rescan).into()],
    );

    let excluded_label: Element<'_, Message> = widget::text::heading("Excluded folders").into();
    let excluded = folder_block(
        &app.settings.draft.excluded,
        app.settings.draft.excluded_input.as_str(),
        "No excluded folders.",
        Message::RemoveExcluded,
        Message::ExcludedInput,
        Message::AddTypedExcluded,
        Message::PickExcluded,
        Vec::new(),
    );

    let theme_index = THEMES.iter().position(|t| *t == app.settings.draft.theme);
    let theme_row: Element<'_, Message> = widget::row::with_children(vec![
        widget::text::body("Theme").into(),
        widget::space::horizontal().width(Length::Fill).into(),
        widget::dropdown(&THEME_LABELS[..], theme_index, Message::SettingsTheme).into(),
    ])
    .spacing(12.0)
    .align_y(Vertical::Center)
    .into();

    let photo_index = app
        .settings
        .draft
        .photo_app
        .as_ref()
        .and_then(|id| app.photo_apps.iter().position(|a| &a.id == id));
    let photo_control: Element<'_, Message> = if app.photo_apps.is_empty() {
        widget::text::body("No installed app can open photos.").into()
    } else {
        widget::dropdown(
            &app.photo_app_labels[..],
            photo_index,
            Message::SettingsPhotoApp,
        )
        .into()
    };
    let photo_row: Element<'_, Message> = widget::row::with_children(vec![
        widget::text::body("Open photos with").into(),
        widget::space::horizontal().width(Length::Fill).into(),
        photo_control,
    ])
    .spacing(12.0)
    .align_y(Vertical::Center)
    .into();
    // Any executable on disk (an AppImage or a portable app) can be added to the list.
    let photo_pick_row: Element<'_, Message> = widget::row::with_children(vec![
        widget::space::horizontal().width(Length::Fill).into(),
        button::standard("Choose another app…")
            .on_press(Message::SettingsChooseApp)
            .into(),
    ])
    .spacing(12.0)
    .align_y(Vertical::Center)
    .into();
    let photo_block: Element<'_, Message> =
        widget::column::with_children(vec![photo_row, photo_pick_row])
            .spacing(8.0)
            .into();

    let gap_row: Element<'_, Message> = widget::row::with_children(vec![
        widget::text::body(format!("Gap between photos: {} px", app.settings.draft.gap)).into(),
        widget::slider(0..=32u32, app.settings.draft.gap, Message::SettingsGap)
            .step(1u32)
            .width(Length::Fixed(FIELD_WIDTH))
            .into(),
    ])
    .spacing(12.0)
    .align_y(Vertical::Center)
    .into();

    let remove_button: Element<'_, Message> = button::standard("Remove duplicates…")
        .on_press_maybe((app.library.duplicate_count > 0).then_some(Message::OpenDuplicates))
        .into();
    let hide_row: Element<'_, Message> = widget::row::with_children(vec![
        widget::checkbox(app.settings.draft.hide_dupes)
            .label("Hide iPhone aspect-ratio duplicates")
            .on_toggle(Message::SettingsHideDupes)
            .into(),
        widget::space::horizontal().width(Length::Fill).into(),
        remove_button,
    ])
    .spacing(12.0)
    .align_y(Vertical::Center)
    .into();

    let copies_button: Element<'_, Message> = button::standard("Remove copies…")
        .on_press_maybe((app.library.copy_scan.extra_copies() > 0).then_some(Message::OpenCopies))
        .into();
    let hide_copies_row: Element<'_, Message> = widget::row::with_children(vec![
        widget::checkbox(app.settings.draft.hide_copies)
            .label("Hide duplicate copies")
            .on_toggle(Message::SettingsHideCopies)
            .into(),
        widget::space::horizontal().width(Length::Fill).into(),
        copies_button,
    ])
    .spacing(12.0)
    .align_y(Vertical::Center)
    .into();

    let pin_set = app.config.pin.is_some();
    let pin_row: Element<'_, Message> = widget::row::with_children(vec![
        widget::text::body(if pin_set { "PIN is set" } else { "No PIN set" }).into(),
        widget::space::horizontal().width(Length::Fill).into(),
        button::standard(if pin_set {
            "Change PIN…"
        } else {
            "Set PIN…"
        })
        .on_press(Message::OpenPinSetup)
        .into(),
    ])
    .spacing(12.0)
    .align_y(Vertical::Center)
    .into();

    let running = app
        .library
        .thumb_progress
        .running
        .load(std::sync::atomic::Ordering::Relaxed);
    let cache_label = if running {
        "Caching thumbnails…".to_string()
    } else {
        format!("{} thumbnails not cached", app.library.uncached)
    };
    let cache_button: Element<'_, Message> = button::standard("Cache all thumbnails")
        .on_press_maybe((!running && app.library.uncached > 0).then_some(Message::CacheAllThumbs))
        .into();
    let cache_row: Element<'_, Message> = widget::row::with_children(vec![
        widget::text::body(cache_label).into(),
        widget::space::horizontal().width(Length::Fill).into(),
        cache_button,
    ])
    .spacing(12.0)
    .align_y(Vertical::Center)
    .into();

    let control: Element<'_, Message> = widget::column::with_children(vec![
        scanned,
        excluded_label,
        excluded,
        theme_row,
        photo_block,
        gap_row,
        hide_row,
        hide_copies_row,
        pin_row,
        cache_row,
        search_panel(app),
    ])
    .spacing(12.0)
    .into();
    // The body scrolls inside a height that fits the window, so nothing is cropped.
    let control: Element<'_, Message> = widget::scrollable(control)
        .height(Length::Fixed(app.settings_body_height()))
        .into();

    dialog::dialog()
        .title("Settings")
        .body("Each folder is scanned recursively for video and image files. Excluded folders inside them are skipped.")
        .control(control)
        .primary_action(
            button::suggested("Save").on_press_maybe(
                (!app.settings.draft.locations.is_empty()).then_some(Message::SaveSettings),
            ),
        )
        .secondary_action(button::standard("Cancel").on_press(Message::CloseSettings))
        .into()
}

/// The Search subpanel: engine selection, installation and labeling controls.
fn search_panel(app: &App) -> Element<'_, Message> {
    let engine_index = SEARCH_ENGINES
        .iter()
        .position(|e| *e == app.settings.draft.search_engine);
    let mut parts: Vec<Element<'_, Message>> = vec![
        widget::text::heading("Search").into(),
        widget::text::caption(
            "Optional local engines generate search tags for your media. Nothing is downloaded until you pick an engine and install it.",
        )
        .into(),
        widget::row::with_children(vec![
            widget::text::body("Search engine").into(),
            widget::space::horizontal().width(Length::Fill).into(),
            widget::dropdown(&SEARCH_LABELS[..], engine_index, Message::SettingsSearchEngine)
                .into(),
        ])
        .spacing(12.0)
        .align_y(Vertical::Center)
        .into(),
    ];

    let engine = app.settings.draft.search_engine;
    if engine != SearchEngine::None {
        let installed = labeling::installed(engine);
        let installing = app.labeling.install_engine == Some(engine);
        if !installed {
            if installing {
                let message = app.labeling.install.message();
                let done = app
                    .labeling
                    .install
                    .done_bytes
                    .load(std::sync::atomic::Ordering::Relaxed);
                let total = app
                    .labeling
                    .install
                    .total_bytes
                    .load(std::sync::atomic::Ordering::Relaxed);
                let fraction = if total > 0 {
                    (done as f32 / total as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let line = if total > 0 {
                    format!(
                        "{message} {} of {}",
                        format_bytes(done),
                        format_bytes(total)
                    )
                } else {
                    message
                };
                parts.push(widget::text::body(line).into());
                parts.push(
                    widget::progress_bar::determinate_linear(fraction)
                        .width(Length::Fill)
                        .girth(Length::Fixed(6.0))
                        .into(),
                );
            } else if let Some(error) = app.labeling.install.error() {
                if app.config.search_engine == engine {
                    parts.push(
                        widget::text::caption(format!("Installation failed: {error}")).into(),
                    );
                }
            }
            parts.push(
                widget::row::with_children(vec![button::suggested("Download and install engine")
                    .on_press_maybe((!installing).then_some(Message::InstallEngine(engine)))
                    .into()])
                .spacing(8.0)
                .into(),
            );
        } else {
            parts.push(widget::text::body("Engine installed").into());
            let state = app.labeling.label.state();
            let job_matches = app.config.search_engine == engine;
            match state {
                LabelRunState::Running if job_matches => {
                    let done = app
                        .labeling
                        .label
                        .done
                        .load(std::sync::atomic::Ordering::Relaxed);
                    let total = app
                        .labeling
                        .label
                        .total
                        .load(std::sync::atomic::Ordering::Relaxed);
                    parts.push(
                        widget::text::caption(format!(
                            "Labeling media: {done} of {total} — {}",
                            app.labeling.label.current()
                        ))
                        .into(),
                    );
                    parts.push(
                        widget::row::with_children(vec![
                            button::standard("Pause")
                                .on_press(Message::PauseLabeling)
                                .into(),
                            button::standard("Stop")
                                .on_press(Message::StopLabeling)
                                .into(),
                        ])
                        .spacing(8.0)
                        .into(),
                    );
                }
                LabelRunState::Paused if job_matches => {
                    let done = app
                        .labeling
                        .label
                        .done
                        .load(std::sync::atomic::Ordering::Relaxed);
                    let total = app
                        .labeling
                        .label
                        .total
                        .load(std::sync::atomic::Ordering::Relaxed);
                    parts.push(
                        widget::text::caption(format!(
                            "Paused: {done} of {total}. It resumes when the app restarts.",
                        ))
                        .into(),
                    );
                    parts.push(
                        widget::row::with_children(vec![
                            button::suggested("Continue")
                                .on_press(Message::ResumeLabeling)
                                .into(),
                            button::standard("Stop")
                                .on_press(Message::StopLabeling)
                                .into(),
                        ])
                        .spacing(8.0)
                        .into(),
                    );
                }
                LabelRunState::Stopped if job_matches => {
                    if let Some(error) = app.labeling.label.error() {
                        parts.push(
                            widget::text::caption(format!("Labeling failed: {error}")).into(),
                        );
                    } else {
                        parts.push(
                            widget::text::caption("Labeling is stopped. Resume to continue.")
                                .into(),
                        );
                    }
                    parts.push(
                        widget::row::with_children(vec![button::suggested("Continue")
                            .on_press(Message::ResumeLabeling)
                            .into()])
                        .spacing(8.0)
                        .into(),
                    );
                }
                _ => {
                    parts.push(
                        widget::row::with_children(vec![button::suggested("Label the media")
                            .on_press(Message::LabelMedia)
                            .into()])
                        .spacing(8.0)
                        .into(),
                    );
                }
            }
        }

        let mut label_actions: Vec<Element<'_, Message>> = Vec::new();
        if installed {
            label_actions.push(
                button::standard("Relabel everything")
                    .on_press(Message::RelabelAll)
                    .into(),
            );
        }
        label_actions.push(
            button::standard("Clear labels")
                .on_press(Message::ClearLabels)
                .into(),
        );
        parts.push(
            widget::row::with_children(label_actions)
                .spacing(8.0)
                .into(),
        );
        parts.push(
            widget::text::caption(
                "Relabel everything clears this engine's labels and labels all media again from scratch, even if labeling is already running.",
            )
            .into(),
        );

        let video_index = VIDEO_MODES
            .iter()
            .position(|m| *m == app.settings.draft.video_label_mode);
        parts.push(
            widget::row::with_children(vec![
                widget::text::body("Label videos from").into(),
                widget::space::horizontal().width(Length::Fill).into(),
                widget::dropdown(
                    &VIDEO_MODE_LABELS[..],
                    video_index,
                    Message::SettingsVideoMode,
                )
                .into(),
            ])
            .spacing(12.0)
            .align_y(Vertical::Center)
            .into(),
        );
        if app.settings.draft.video_label_mode == VideoLabelMode::SampleFrames {
            parts.push(
                widget::row::with_children(vec![
                    widget::text::body(format!(
                        "Sample every {} seconds",
                        app.settings.draft.video_sample_secs
                    ))
                    .into(),
                    widget::slider(
                        1..=60u32,
                        app.settings.draft.video_sample_secs,
                        Message::SettingsVideoSecs,
                    )
                    .step(1u32)
                    .width(Length::Fixed(220.0))
                    .into(),
                ])
                .spacing(12.0)
                .align_y(Vertical::Center)
                .into(),
            );
            parts.push(
                widget::row::with_children(vec![
                    widget::text::body(format!(
                        "Maximum frames per video: {}",
                        app.settings.draft.video_max_frames
                    ))
                    .into(),
                    widget::slider(
                        1..=32u32,
                        app.settings.draft.video_max_frames,
                        Message::SettingsVideoMaxFrames,
                    )
                    .step(1u32)
                    .width(Length::Fixed(220.0))
                    .into(),
                ])
                .spacing(12.0)
                .align_y(Vertical::Center)
                .into(),
            );
            parts.push(
                widget::text::caption(
                    "Frames are sampled at 0 s, N s, 2N s… and their tags are combined; tags seen in more frames come first.",
                )
                .into(),
            );
        } else {
            parts.push(
                widget::text::caption("Each video is labeled from one frame about one second in.")
                    .into(),
            );
        }
    }

    widget::container(widget::column::with_children(parts).spacing(8.0))
        .padding(12)
        .width(Length::Fill)
        .class(cosmic::theme::Container::Card)
        .into()
}
