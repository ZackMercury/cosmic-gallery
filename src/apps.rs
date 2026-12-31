//! Apps that can open photos and videos, read from the freedesktop desktop entries, so
//! the list matches the one the desktop's own "Open With" shows. Programs the user picks
//! from disk (AppImages, portable apps) are added to the same list.

use crate::config::CustomApp;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// Desktop file name, e.g. `org.gnome.eog.desktop`, or `custom:<path>` for a
    /// program picked from disk. This is what the config saves.
    pub id: String,
    pub name: String,
    pub exec: String,
    /// `Icon=` from the desktop entry: a theme icon name or an absolute file path.
    pub icon: Option<String>,
    /// Set for a program picked from disk: the executable to run, with the file
    /// path as its only argument. `None` for desktop entries.
    pub program: Option<PathBuf>,
}

/// The `Desktop Entry` fields the gallery reads.
#[derive(Debug, Default, PartialEq, Eq)]
struct Entry {
    name: Option<String>,
    exec: Option<String>,
    icon: Option<String>,
    mimes: Vec<String>,
    hidden: bool,
    is_application: bool,
}

/// Parses the `[Desktop Entry]` section of a desktop file. Localised keys such as
/// `Name[de]` are ignored.
fn parse_entry(text: &str) -> Entry {
    let mut entry = Entry::default();
    let mut in_section = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_section = line == "[Desktop Entry]";
            continue;
        }
        if !in_section {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "Type" => entry.is_application = value.trim() == "Application",
            "Name" => entry.name = Some(value.trim().to_string()),
            "Exec" => entry.exec = Some(value.trim().to_string()),
            "Icon" => entry.icon = Some(value.trim().to_string()),
            "MimeType" => {
                entry.mimes = value
                    .split(';')
                    .filter(|m| !m.is_empty())
                    .map(str::to_string)
                    .collect()
            }
            "NoDisplay" | "Hidden" => entry.hidden |= value.trim() == "true",
            _ => {}
        }
    }
    entry
}

/// Directories that hold desktop entries, highest priority first: the user's own
/// entries override the system's. Snap and system Flatpak keep their exported entries
/// outside the usual data dirs, so they are added explicitly.
fn entry_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let data = crate::paths::xdg_data_home();
    out.push(data.join("applications"));
    out.push(data.join("flatpak/exports/share/applications"));
    for dir in crate::paths::xdg_data_dirs() {
        out.push(dir.join("applications"));
        out.push(dir.join("flatpak/exports/share/applications"));
    }
    out.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
    out.push(PathBuf::from("/var/lib/snapd/desktop/applications"));
    let mut seen = HashSet::new();
    out.retain(|dir| seen.insert(dir.clone()));
    out
}

/// Entries that launch nothing: snapd writes its daemon entries with `Exec=/usr/bin/false`.
fn is_placeholder(entry: &Entry) -> bool {
    entry
        .exec
        .as_deref()
        .and_then(|exec| tokenize(exec).into_iter().next())
        .is_some_and(|program| program == "/usr/bin/false" || program == "/bin/false")
}

/// True when the entry declares a MIME type the gallery opens: any `image/…` type
/// for photos, any `video/…` type for videos. The whole family counts because some
/// apps only declare an editing format of their own (Krita lists `image/openraster`).
fn handles(entry: &Entry, video: bool) -> bool {
    let prefix = if video { "video/" } else { "image/" };
    entry.mimes.iter().any(|m| m.starts_with(prefix))
}

/// Apps from the desktop entries that can open photos (`video == false`) or videos
/// (`video == true`), sorted by name.
fn desktop_apps(video: bool) -> Vec<App> {
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for dir in entry_dirs() {
        let Ok(files) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = files
            .flatten()
            .map(|f| f.path())
            .filter(|p| p.extension().is_some_and(|e| e == "desktop"))
            .collect();
        paths.sort();
        for path in paths {
            let Some(id) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            // The first copy of an id wins, even when it is not a matching app.
            if !seen.insert(id.clone()) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let entry = parse_entry(&text);
            if !entry.is_application
                || entry.hidden
                || !handles(&entry, video)
                || is_placeholder(&entry)
            {
                continue;
            }
            let (Some(name), Some(exec)) = (entry.name, entry.exec) else {
                continue;
            };
            apps.push(App {
                id,
                name,
                exec,
                icon: entry.icon,
                program: None,
            });
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

/// Every app that can open photos (`video == false`) or videos (`video == true`), by
/// name: the desktop entries plus the programs the user picked from disk.
pub fn apps_for(video: bool, custom: &[CustomApp]) -> Vec<App> {
    let mut apps = desktop_apps(video);
    for picked in custom {
        apps.push(App::from_custom(picked));
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

/// The config id of a program picked from disk.
pub fn custom_id(path: &Path) -> String {
    format!("custom:{}", path.display())
}

/// A remembered app for a program picked from disk. It is named after the file,
/// without its extension (`Lens.AppImage` becomes `Lens`).
pub fn custom_app(path: &Path) -> CustomApp {
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| path.display().to_string());
    CustomApp {
        name,
        path: path.to_path_buf(),
    }
}

impl App {
    /// The app for a program picked from disk. It runs directly with the file path.
    pub fn from_custom(custom: &CustomApp) -> Self {
        Self {
            id: custom_id(&custom.path),
            name: custom.name.clone(),
            exec: String::new(),
            icon: None,
            program: Some(custom.path.clone()),
        }
    }
}

/// True when `path` is a file the gallery can run: a regular file with some
/// execute bit set.
pub fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.is_file()
        && path
            .metadata()
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
}

/// Splits an `Exec=` value into arguments, following the desktop entry quoting rules.
fn tokenize(exec: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut has_token = false;
    let mut quoted = false;
    let mut single = false;
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' if !quoted => {
                single = !single;
                has_token = true;
            }
            '"' if !single => {
                quoted = !quoted;
                has_token = true;
            }
            '\\' if quoted && !single => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            c if c.is_whitespace() && !quoted && !single => {
                if has_token {
                    out.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            c => {
                current.push(c);
                has_token = true;
            }
        }
    }
    if has_token {
        out.push(current);
    }
    out
}

/// The command line for opening `file`: field codes are replaced with the file path,
/// and the file is appended when the entry has no field code.
fn command_for(exec: &str, file: &Path) -> Vec<String> {
    let path = file.to_string_lossy().into_owned();
    let mut args = Vec::new();
    let mut used_file = false;
    for token in tokenize(exec) {
        match token.as_str() {
            "%f" | "%F" | "%u" | "%U" => {
                args.push(path.clone());
                used_file = true;
            }
            // Icon, name and file-location codes carry nothing the gallery can pass.
            // `@@u ... @@` brackets Chromium's URL argument; the bracket words are not arguments.
            "%i" | "%c" | "%k" | "@@" | "@@u" => {}
            other => {
                let mut value = String::new();
                let mut chars = other.chars().peekable();
                while let Some(c) = chars.next() {
                    if c != '%' {
                        value.push(c);
                        continue;
                    }
                    match chars.next() {
                        Some('%') => value.push('%'),
                        Some('f' | 'F' | 'u' | 'U') => {
                            value.push_str(&path);
                            used_file = true;
                        }
                        _ => {}
                    }
                }
                if !value.is_empty() {
                    args.push(value);
                }
            }
        }
    }
    if !used_file {
        args.push(path);
    }
    args
}

/// A tiny mpv script that makes Esc close the window. mpv's built-in Esc only
/// leaves fullscreen, but a viewer the gallery opens should close on Esc.
const MPV_ESC_SCRIPT: &str =
    "mp.add_key_binding(\"ESC\", \"gallery-quit\", function() mp.command(\"quit\") end)\n";

/// The mpv flags the gallery uses everywhere it starts mpv: software decode (the
/// NVDEC path corrupts some HEVC frames), a maximized window, and Esc to close.
pub fn mpv_args() -> Vec<String> {
    let mut args = vec![
        "--hwdec=no".to_string(),
        "--window-maximized=yes".to_string(),
    ];
    if let Some(script) = mpv_esc_script() {
        args.push(format!("--script={}", script.display()));
    }
    args
}

/// Writes the Esc-to-quit script into the cache directory and returns its path.
/// `None` when the cache cannot be written: mpv still runs, just without Esc.
fn mpv_esc_script() -> Option<PathBuf> {
    let path = crate::cache::root().join("mpv-close-on-esc.lua");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(MPV_ESC_SCRIPT) {
        let dir = path.parent()?;
        std::fs::create_dir_all(dir).ok()?;
        std::fs::write(&path, MPV_ESC_SCRIPT).ok()?;
    }
    Some(path)
}

/// Opens `file` with `app`, without a shell.
pub fn launch(app: &App, file: &Path) -> Result<(), String> {
    let (program, mut args) = match &app.program {
        // A program picked from disk: hand it the file as its only argument.
        Some(program) => (program.clone(), vec![file.to_string_lossy().into_owned()]),
        None => {
            let mut argv = command_for(&app.exec, file).into_iter();
            let program = argv
                .next()
                .ok_or_else(|| format!("{} has no command to run", app.name))?;
            (PathBuf::from(program), argv.collect())
        }
    };
    // mpv gets the gallery's flags here too, so opening a video with mpv from
    // "Open with" behaves like opening it from the tile. Flags the desktop entry
    // already sets (same option name) are left as the entry has them.
    if program.file_name().is_some_and(|n| n == "mpv") {
        let mut flags: Vec<String> = mpv_args()
            .into_iter()
            .filter(|flag| {
                let name = flag.split_once('=').map_or(flag.as_str(), |(name, _)| name);
                !args
                    .iter()
                    .any(|arg| arg == flag || arg == name || arg.starts_with(&format!("{name}=")))
            })
            .collect();
        flags.append(&mut args);
        args = flags;
    }
    Command::new(&program)
        .args(args)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("{}: {e}", app.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_main_section_only() {
        let text = "[Desktop Entry]\nType=Application\nName=Viewer\nName[de]=Anzeiger\nExec=viewer %U\nIcon=org.example.Viewer\nMimeType=image/png;image/jpeg;\n[Desktop Action New]\nName=Other\nExec=other\n";
        let e = parse_entry(text);
        assert!(e.is_application);
        assert_eq!(e.name.as_deref(), Some("Viewer"));
        assert_eq!(e.exec.as_deref(), Some("viewer %U"));
        assert_eq!(e.icon.as_deref(), Some("org.example.Viewer"));
        assert_eq!(e.mimes, vec!["image/png", "image/jpeg"]);
    }

    #[test]
    fn whole_image_and_video_families_qualify() {
        let krita = parse_entry(
            "[Desktop Entry]\nType=Application\nName=Krita\nExec=krita\nMimeType=application/x-krita;image/openraster;\n",
        );
        let vlc = parse_entry(
            "[Desktop Entry]\nType=Application\nName=VLC\nExec=vlc\nMimeType=audio/mpeg;video/mp4;\n",
        );
        assert!(handles(&krita, false));
        assert!(!handles(&krita, true));
        assert!(!handles(&vlc, false));
        assert!(handles(&vlc, true));
    }

    #[test]
    fn tokenizes_quotes_and_escapes() {
        assert_eq!(
            tokenize(r#"brave --app="a b" "c \"d\"" %U"#),
            vec!["brave", "--app=a b", r#"c "d""#, "%U"]
        );
    }

    #[test]
    fn single_quoted_words_stay_together() {
        assert_eq!(
            tokenize("flatpak 'run' '--command=brave' 'com.brave.Browser' '%U'"),
            vec![
                "flatpak",
                "run",
                "--command=brave",
                "com.brave.Browser",
                "%U"
            ]
        );
    }

    #[test]
    fn chromium_url_markers_are_not_passed_on() {
        let file = Path::new("/p/a.png");
        assert_eq!(
            command_for("brave @@u %U @@", file),
            vec!["brave", "/p/a.png"]
        );
    }

    #[test]
    fn placeholder_entries_are_recognised() {
        let daemon =
            parse_entry("[Desktop Entry]\nType=Application\nName=x\nExec=/usr/bin/false\n");
        assert!(is_placeholder(&daemon));
        let real = parse_entry("[Desktop Entry]\nType=Application\nName=x\nExec=eog %U\n");
        assert!(!is_placeholder(&real));
    }

    #[test]
    fn expands_field_codes_to_the_file() {
        let file = Path::new("/p/a b.png");
        assert_eq!(command_for("eog %U", file), vec!["eog", "/p/a b.png"]);
        assert_eq!(
            command_for("viewer --file=%f", file),
            vec!["viewer", "--file=/p/a b.png"]
        );
        assert_eq!(
            command_for("tool %i %c 100%%", file),
            vec!["tool", "100%", "/p/a b.png"]
        );
    }

    #[test]
    fn a_program_picked_from_disk_is_its_own_app() {
        let path = Path::new("/home/u/Apps/Lens.AppImage");
        let picked = custom_app(path);
        assert_eq!(picked.name, "Lens");
        let app = App::from_custom(&picked);
        assert_eq!(app.id, "custom:/home/u/Apps/Lens.AppImage");
        assert_eq!(app.program.as_deref(), Some(path));
        assert_eq!(app.exec, "");
    }

    #[test]
    fn executables_need_the_execute_bit() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir();
        let path = dir.join(format!("cosmic-gallery-exec-test-{}", std::process::id()));
        std::fs::write(&path, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!is_executable(&path));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(is_executable(&path));
        let _ = std::fs::remove_file(&path);
        assert!(!is_executable(&path));
    }
}
