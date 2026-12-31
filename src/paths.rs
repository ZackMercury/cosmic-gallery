//! Central XDG and app path resolution.
//!
//! Every environment-dependent path lives here so tests and packaging can
//! redirect all state with `XDG_CONFIG_HOME`, `XDG_CACHE_HOME`,
//! `XDG_DATA_HOME`, `XDG_DATA_DIRS`, or `COSMIC_GALLERY_DATA_DIR`.

use std::path::PathBuf;

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

pub fn xdg_config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"))
}

pub fn xdg_cache_home() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".cache"))
}

pub fn xdg_data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/share"))
}

pub fn xdg_data_dirs() -> Vec<PathBuf> {
    match std::env::var("XDG_DATA_DIRS") {
        Ok(dirs) if !dirs.is_empty() => dirs
            .split(':')
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .collect(),
        _ => vec![
            PathBuf::from("/usr/local/share"),
            PathBuf::from("/usr/share"),
        ],
    }
}

/// `$XDG_CONFIG_HOME/cosmic-gallery`
pub fn config_dir() -> PathBuf {
    xdg_config_home().join("cosmic-gallery")
}

pub fn config_file() -> PathBuf {
    config_dir().join("config.json")
}

/// `$XDG_CACHE_HOME/cosmic-gallery`
pub fn cache_dir() -> PathBuf {
    xdg_cache_home().join("cosmic-gallery")
}

/// App data (search engines, models, labels). `COSMIC_GALLERY_DATA_DIR`
/// overrides the default `~/.cosmic-gallery` for headless tests.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("COSMIC_GALLERY_DATA_DIR").filter(|s| !s.is_empty()) {
        return PathBuf::from(dir);
    }
    home().join(".cosmic-gallery")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_dir_honors_override() {
        std::env::set_var("COSMIC_GALLERY_DATA_DIR", "/tmp/cg-paths-test");
        assert_eq!(data_dir(), PathBuf::from("/tmp/cg-paths-test"));
        std::env::remove_var("COSMIC_GALLERY_DATA_DIR");
    }
}
