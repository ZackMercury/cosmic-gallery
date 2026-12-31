//! Icon-theme fallback.
//!
//! libcosmic defaults to the `Cosmic` icon theme (from cosmic-toolkit
//! config). On distros without `cosmic-icons`, every symbolic icon — the
//! three-dot menu, window controls, search, dropdown arrows, checkmarks —
//! renders as an empty button. If the configured theme is not installed,
//! point libcosmic at a theme the distro does ship.

use std::path::{Path, PathBuf};

/// Themes to try, in order, when the configured theme is missing. All of
/// these ship the freedesktop/GTK symbolic icons libcosmic asks for.
pub const FALLBACK_THEMES: &[&str] = &[
    "Adwaita",
    "breeze",
    "breeze-dark",
    "Pop",
    "gnome",
    "Yaru",
    "Papirus",
    "Papirus-Dark",
];

/// A theme exists when its `index.theme` is under one of the icon bases.
pub fn theme_in_dirs(name: &str, bases: &[PathBuf]) -> bool {
    bases
        .iter()
        .any(|base| base.join(name).join("index.theme").is_file())
}

/// The XDG icon directories, in lookup order.
pub fn icon_bases() -> Vec<PathBuf> {
    let mut bases = Vec::new();
    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        let home = PathBuf::from(home);
        match std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            Some(data) => bases.push(PathBuf::from(data).join("icons")),
            None => bases.push(home.join(".local/share/icons")),
        }
        bases.push(home.join(".icons"));
    }
    match std::env::var("XDG_DATA_DIRS") {
        Ok(dirs) if !dirs.is_empty() => {
            for dir in dirs.split(':').filter(|p| !p.is_empty()) {
                bases.push(Path::new(dir).join("icons"));
            }
        }
        _ => {
            bases.push(PathBuf::from("/usr/local/share/icons"));
            bases.push(PathBuf::from("/usr/share/icons"));
        }
    }
    bases
}

/// Returns the configured theme's replacement, or `None` when the configured
/// theme is installed and should be kept.
pub fn fallback_for(configured: &str, installed: impl Fn(&str) -> bool) -> Option<String> {
    if installed(configured) {
        return None;
    }
    FALLBACK_THEMES
        .iter()
        .find(|theme| installed(theme))
        .map(|theme| (*theme).to_string())
}

/// Fallback for the current machine, using libcosmic's configured theme.
pub fn fallback_icon_theme() -> Option<String> {
    let configured = cosmic::config::icon_theme();
    let bases = icon_bases();
    fallback_for(&configured, |name| theme_in_dirs(name, &bases))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_configured_theme_when_installed() {
        assert_eq!(fallback_for("Cosmic", |name| name == "Cosmic"), None);
    }

    #[test]
    fn picks_adwaita_before_breeze_when_cosmic_is_missing() {
        let picked = fallback_for("Cosmic", |name| name == "breeze" || name == "Adwaita");
        assert_eq!(picked.as_deref(), Some("Adwaita"));
    }

    #[test]
    fn picks_breeze_when_that_is_the_only_system_theme() {
        let picked = fallback_for("Cosmic", |name| name == "breeze");
        assert_eq!(picked.as_deref(), Some("breeze"));
    }

    #[test]
    fn returns_none_when_no_theme_is_installed() {
        assert_eq!(fallback_for("Cosmic", |_| false), None);
    }

    #[test]
    fn theme_lookup_checks_the_bases_for_index_theme() {
        let tmp = std::env::temp_dir().join(format!("cg-icons-test-{}", std::process::id()));
        let theme_dir = tmp.join("Adwaita");
        std::fs::create_dir_all(&theme_dir).unwrap();
        std::fs::write(
            theme_dir.join("index.theme"),
            "[Icon Theme]\nName=Adwaita\n",
        )
        .unwrap();
        assert!(theme_in_dirs("Adwaita", &[tmp.clone()]));
        assert!(!theme_in_dirs("Cosmic", &[tmp.clone()]));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
