//! Locates the external programs and libraries the app uses. A copy shipped with the
//! app (`bin/` and `lib/` beside the binary) is used first; otherwise the system's
//! copy is found through `PATH`.

use std::path::{Path, PathBuf};

fn app_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf)
}

/// The directory of bundled files under `sub` (`bin` or `lib`) beside the binary,
/// when the package ships one.
pub fn bundled_dir(sub: &str) -> Option<PathBuf> {
    let dir = app_dir()?.join(sub);
    dir.is_dir().then_some(dir)
}

fn bundled(sub: &str, name: &str) -> Option<PathBuf> {
    let p = app_dir()?.join(sub).join(name);
    p.is_file().then_some(p)
}

/// The program to run for `name`: the bundled copy when the package has one,
/// otherwise the bare name, which `Command` resolves through `PATH`.
pub fn program(name: &str) -> PathBuf {
    bundled("bin", name).unwrap_or_else(|| PathBuf::from(name))
}

/// Whether the program can run: bundled, or found on `PATH`.
pub fn available(name: &str) -> bool {
    bundled("bin", name).is_some()
        || std::env::var_os("PATH")
            .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(name).is_file()))
            .unwrap_or(false)
}

/// The shared library for `dlopen`: the bundled copy when present, otherwise the bare name.
pub fn library(name: &str) -> PathBuf {
    bundled("lib", name).unwrap_or_else(|| PathBuf::from(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falls_back_to_the_bare_name_without_a_bundle() {
        // Test binaries run from target/, where nothing is bundled.
        assert_eq!(program("ffprobe"), PathBuf::from("ffprobe"));
        assert_eq!(library("libheif.so.1"), PathBuf::from("libheif.so.1"));
    }

    #[test]
    fn finds_programs_on_path() {
        assert!(available("sh"));
        assert!(!available("definitely-not-a-real-program-xyz"));
    }
}
