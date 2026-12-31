mod app;
mod apps;
mod cache;
mod calendar;
mod clip;
mod config;
mod decode;
mod duplicates;
mod geo;
mod heif;
mod icons;
mod labeling;
mod layout;
mod map;
mod media;
mod message;
mod metadata;
mod paths;
mod pin;
mod profile;
mod stamp;
mod thumbs;
mod tools;
mod ui;

use cosmic::app::run;
use cosmic::app::Settings;
use cosmic::iced::Size;

fn install_panic_log() {
    std::panic::set_hook(Box::new(|info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        let text = format!("{info}\n{backtrace}\n");
        eprintln!("{text}");
        let dir = cache::root();
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("panic.log"))
        {
            use std::io::Write;
            let _ = writeln!(file, "{text}\n---");
        }
    }));
}

fn main() {
    install_panic_log();
    // A bundled libheif keeps its codec plugins in lib/libheif/plugins. libheif
    // reads LIBHEIF_PLUGIN_PATH instead of its compiled-in system directory when
    // the variable is set, so point it there before any decoding thread starts.
    if let Some(lib_dir) = tools::bundled_dir("lib") {
        let plugins = lib_dir.join("libheif").join("plugins");
        if lib_dir.join("libheif.so.1").is_file()
            && plugins.is_dir()
            && std::env::var_os("LIBHEIF_PLUGIN_PATH").is_none()
        {
            std::env::set_var("LIBHEIF_PLUGIN_PATH", plugins);
        }
    }
    let mut settings = Settings::default().size(Size::new(1200.0, 800.0));
    // On distros without the Cosmic icon theme, use an installed desktop
    // theme instead of rendering every symbolic icon as an empty button.
    if let Some(theme) = icons::fallback_icon_theme() {
        settings = settings.default_icon_theme(theme);
    }
    run::<app::App>(settings, ()).unwrap_or_else(|err| eprintln!("{}:", err));
}
