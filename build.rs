//! Link setting for the installed app: the bundled libraries in `lib/` beside
//! the binary.
//!
//! The app loads libheif with `dlopen`, and libheif in turn loads its codec
//! plugins and their dependencies (libde265, libaom, libsharpyuv). `$ORIGIN/lib`
//! lets all of those resolve from the package's own `lib/`.
//!
//! `--disable-new-dtags` writes DT_RPATH rather than DT_RUNPATH: RPATH is
//! inherited by dlopen'ed libraries when they resolve their own dependencies,
//! RUNPATH is not.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-arg-bin=cosmic-gallery=-Wl,--disable-new-dtags");
        println!("cargo:rustc-link-arg-bin=cosmic-gallery=-Wl,-rpath,$ORIGIN/lib");
    }
}
