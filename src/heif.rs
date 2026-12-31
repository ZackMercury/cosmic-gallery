//! Runtime binding to libheif for HEIF, HEIC and AVIF pixel decoding.
//!
//! `libheif.so.1` is loaded with `dlopen` (through `libloading`). That means:
//! - the app builds without libheif headers or `-dev` packages;
//! - when the library is absent, [`decode_rgba`] returns `None` and those
//!   files show as placeholders instead of breaking the app.
//!
//! Signatures and enum values match libheif's public headers (1.17):
//! `heif_colorspace_RGB = 1`, `heif_chroma_interleaved_RGBA = 11`,
//! `heif_channel_interleaved = 10`. libheif applies the file's rotation and
//! mirror transforms during decode, so the returned pixels are upright.

use libloading::Library;
use std::ffi::c_void;
use std::os::raw::{c_char, c_int};
use std::ptr;
use std::sync::OnceLock;

const COLORSPACE_RGB: c_int = 1;
const CHROMA_INTERLEAVED_RGBA: c_int = 11;
const CHANNEL_INTERLEAVED: c_int = 10;

/// `struct heif_error` returned by value. `code == 0` means success.
#[repr(C)]
#[derive(Clone, Copy)]
struct HeifError {
    code: c_int,
    _subcode: c_int,
    _message: *const c_char,
}

type ContextAlloc = unsafe extern "C" fn() -> *mut c_void;
type ContextFree = unsafe extern "C" fn(*mut c_void);
type ReadMemory =
    unsafe extern "C" fn(*mut c_void, *const c_void, usize, *const c_void) -> HeifError;
type PrimaryHandle = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> HeifError;
type HandleRelease = unsafe extern "C" fn(*mut c_void);
type DecodeImage =
    unsafe extern "C" fn(*const c_void, *mut *mut c_void, c_int, c_int, *const c_void) -> HeifError;
type ImageDimension = unsafe extern "C" fn(*const c_void, c_int) -> c_int;
type ImagePlane = unsafe extern "C" fn(*const c_void, c_int, *mut c_int) -> *const u8;
type ImageRelease = unsafe extern "C" fn(*mut c_void);

/// Resolved entry points. `_lib` keeps the library mapped for the process lifetime.
struct Api {
    _lib: Library,
    context_alloc: ContextAlloc,
    context_free: ContextFree,
    read_memory: ReadMemory,
    primary_handle: PrimaryHandle,
    handle_release: HandleRelease,
    decode_image: DecodeImage,
    image_width: ImageDimension,
    image_height: ImageDimension,
    image_plane: ImagePlane,
    image_release: ImageRelease,
}

// SAFETY: the function pointers are plain code addresses and the library
// handle is only held, never used to call into Rust-owned state.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

fn load() -> Option<Api> {
    // SAFETY: loading libheif runs its constructors; it is a trusted system library.
    let lib = unsafe { Library::new(crate::tools::library("libheif.so.1")) }.ok()?;
    // SAFETY: each symbol is copied out as a fn pointer whose type matches the
    // libheif 1.17 C prototype; `lib` outlives the copies because it is stored in `Api`.
    unsafe {
        Some(Api {
            context_alloc: *lib.get::<ContextAlloc>(b"heif_context_alloc\0").ok()?,
            context_free: *lib.get::<ContextFree>(b"heif_context_free\0").ok()?,
            read_memory: *lib
                .get::<ReadMemory>(b"heif_context_read_from_memory_without_copy\0")
                .ok()?,
            primary_handle: *lib
                .get::<PrimaryHandle>(b"heif_context_get_primary_image_handle\0")
                .ok()?,
            handle_release: *lib
                .get::<HandleRelease>(b"heif_image_handle_release\0")
                .ok()?,
            decode_image: *lib.get::<DecodeImage>(b"heif_decode_image\0").ok()?,
            image_width: *lib.get::<ImageDimension>(b"heif_image_get_width\0").ok()?,
            image_height: *lib.get::<ImageDimension>(b"heif_image_get_height\0").ok()?,
            // The deprecated variant: present in every libheif release, unlike
            // `_readonly2`, which is missing from the installed 1.17.6.
            image_plane: *lib
                .get::<ImagePlane>(b"heif_image_get_plane_readonly\0")
                .ok()?,
            image_release: *lib.get::<ImageRelease>(b"heif_image_release\0").ok()?,
            _lib: lib,
        })
    }
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(load).as_ref()
}

/// Decodes the primary image of a HEIF/HEIC/AVIF file to `(width, height, RGBA8)`.
///
/// Returns `None` when libheif is missing, the file is unreadable, or the
/// codec is unsupported.
pub fn decode_rgba(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let api = api()?;
    // SAFETY: every pointer is checked for null before use. Each libheif object
    // is released on every path after it was created. `bytes` outlives `ctx`
    // because the whole decode happens inside this function, and the image
    // rows are copied out before `image_release`.
    unsafe {
        let ctx = (api.context_alloc)();
        if ctx.is_null() {
            return None;
        }
        let result = decode_in(api, ctx, bytes);
        (api.context_free)(ctx);
        result
    }
}

unsafe fn decode_in(api: &Api, ctx: *mut c_void, bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let read = (api.read_memory)(ctx, bytes.as_ptr().cast(), bytes.len(), ptr::null());
    if read.code != 0 {
        return None;
    }
    let mut handle: *mut c_void = ptr::null_mut();
    if (api.primary_handle)(ctx, &mut handle).code != 0 || handle.is_null() {
        return None;
    }
    let decoded = decode_handle(api, handle);
    (api.handle_release)(handle);
    decoded
}

unsafe fn decode_handle(api: &Api, handle: *mut c_void) -> Option<(u32, u32, Vec<u8>)> {
    let mut image: *mut c_void = ptr::null_mut();
    let status = (api.decode_image)(
        handle,
        &mut image,
        COLORSPACE_RGB,
        CHROMA_INTERLEAVED_RGBA,
        ptr::null(),
    );
    if status.code != 0 || image.is_null() {
        return None;
    }
    let out = copy_rows(api, image);
    (api.image_release)(image);
    out
}

unsafe fn copy_rows(api: &Api, image: *mut c_void) -> Option<(u32, u32, Vec<u8>)> {
    let width = usize::try_from((api.image_width)(image, CHANNEL_INTERLEAVED)).ok()?;
    let height = usize::try_from((api.image_height)(image, CHANNEL_INTERLEAVED)).ok()?;
    let mut stride: c_int = 0;
    let plane = (api.image_plane)(image, CHANNEL_INTERLEAVED, &mut stride);
    let row_bytes = width.checked_mul(4)?;
    let stride = usize::try_from(stride).ok()?;
    if width == 0 || height == 0 || plane.is_null() || stride < row_bytes {
        return None;
    }
    let mut rgba = Vec::with_capacity(row_bytes * height);
    for row in 0..height {
        // SAFETY (within the unsafe fn): libheif guarantees `height` rows of
        // `stride` bytes, of which the first `row_bytes` are pixel data.
        rgba.extend_from_slice(std::slice::from_raw_parts(
            plane.add(row * stride),
            row_bytes,
        ));
    }
    Some((width as u32, height as u32, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_a_real_heic_file() {
        let path = std::path::Path::new(
            "/media/dreamingmadness/Data/Media/Phone cup/100APPLE/IMG_0004.HEIC",
        );
        if !path.exists() {
            eprintln!("sample HEIC not present; skipping");
            return;
        }
        assert!(
            api().is_some(),
            "libheif.so.1 must be loadable on this machine"
        );
        let bytes = std::fs::read(path).unwrap();
        let (w, h, rgba) = decode_rgba(&bytes).expect("decode");
        assert_eq!(rgba.len(), (w * h * 4) as usize);
        assert_eq!((w, h), (2320, 3088));
    }
}
