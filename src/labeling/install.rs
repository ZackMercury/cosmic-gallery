//! Engine installation: downloads, wheels, llama.cpp runtime and model files.

use super::locations::*;
use crate::config::SearchEngine;
use flate2::read::GzDecoder;
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

const USER_AGENT: &str = "COSMIC-Gallery/0.1 (local desktop photo viewer)";

pub fn installed(engine: SearchEngine) -> bool {
    match engine {
        SearchEngine::None => false,
        SearchEngine::WaifuDiffusion => {
            wd_app_dir().join(".installed").is_file()
                && wd_model_path().is_file()
                && wd_tags_path().is_file()
                && wd_script_path().is_file()
                && wd_py_dir().join("onnxruntime").is_dir()
                && wd_py_dir().join("numpy").is_dir()
        }
        SearchEngine::Gemma4B => {
            llama_dir().join(".installed").is_file()
                && gemma_model_path().is_file()
                && gemma_mmproj_path().is_file()
                && llama_server_path().is_some()
        }
    }
}

pub fn engine_label(engine: SearchEngine) -> &'static str {
    match engine {
        SearchEngine::None => "None",
        SearchEngine::WaifuDiffusion => "Local WaifuDiffusion tagger",
        SearchEngine::Gemma4B => "Local Gemma 4B",
    }
}

// ---------------------------------------------------------------------------
// Installation

/// Shared download/install status shown in the Settings subpanel.
#[derive(Debug, Default)]
pub struct InstallControl {
    pub running: AtomicBool,
    pub done_bytes: AtomicU64,
    pub total_bytes: AtomicU64,
    pub message: Mutex<String>,
    pub error: Mutex<Option<String>>,
}

impl InstallControl {
    pub fn message(&self) -> String {
        self.message.lock().map(|m| m.clone()).unwrap_or_default()
    }
    pub fn error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|e| e.clone())
    }
}

struct DownloadSpec {
    url: &'static str,
    dest: PathBuf,
    size: u64,
    label: &'static str,
}

const WD_MODEL_URL: &str =
    "https://huggingface.co/SmilingWolf/wd-vit-tagger-v3/resolve/main/model.onnx";
const WD_TAGS_URL: &str =
    "https://huggingface.co/SmilingWolf/wd-vit-tagger-v3/resolve/main/selected_tags.csv";
const NUMPY_URL: &str = "https://files.pythonhosted.org/packages/5d/fe/d2987a3ed1ea262dd5aeaea3d2cfd3a9901d1abbb77b27ee024ce7135dd6/numpy-2.6.0-cp312-cp312-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl";
const ONNXRUNTIME_URL: &str = "https://files.pythonhosted.org/packages/a3/81/55845186c20cba59f614991f4065dea148e48eeb9749893768c85ce64327/onnxruntime-1.32.0-cp312-cp312-manylinux_2_28_x86_64.whl";

const LLAMA_TAG: &str = "b13810";
const LLAMA_RUNTIME_URL: &str = "https://github.com/ggml-org/llama.cpp/releases/download/b13810/llama-b13810-bin-ubuntu-cuda-13.5-x64.tar.gz";
const LLAMA_RUNTIME_SIZE: u64 = 228_715_899;
const LLAMA_CUDART_URL: &str = "https://github.com/ggml-org/llama.cpp/releases/download/b13810/cudart-llama-b13810-bin-ubuntu-cuda-13.5-x64.tar.gz";
const LLAMA_CUDART_SIZE: u64 = 444_080_246;
const GEMMA_MODEL_URL: &str =
    "https://huggingface.co/unsloth/gemma-4-E4B-it-GGUF/resolve/main/gemma-4-E4B-it-UD-IQ2_M.gguf";
const GEMMA_MODEL_SIZE: u64 = 3_545_083_008;
const GEMMA_MMPROJ_URL: &str =
    "https://huggingface.co/unsloth/gemma-4-E4B-it-GGUF/resolve/main/mmproj-F16.gguf";
const GEMMA_MMPROJ_SIZE: u64 = 990_372_672;

/// Downloads and installs `engine`. Blocking: call on tokio's blocking pool.
pub fn install(engine: SearchEngine, ctrl: &InstallControl) -> Result<(), String> {
    ctrl.running.store(true, Ordering::Relaxed);
    ctrl.done_bytes.store(0, Ordering::Relaxed);
    ctrl.total_bytes.store(0, Ordering::Relaxed);
    *ctrl.error.lock().unwrap() = None;
    *ctrl.message.lock().unwrap() = "Preparing download…".to_string();
    let result = match engine {
        SearchEngine::None => Err("No search engine selected.".to_string()),
        SearchEngine::WaifuDiffusion => install_wd(ctrl),
        SearchEngine::Gemma4B => install_gemma(ctrl),
    };
    match &result {
        Ok(()) => *ctrl.message.lock().unwrap() = "Installed.".to_string(),
        Err(error) => {
            *ctrl.message.lock().unwrap() = "Installation failed.".to_string();
            *ctrl.error.lock().unwrap() = Some(error.clone());
        }
    }
    ctrl.running.store(false, Ordering::Relaxed);
    result
}

fn set_message(ctrl: &InstallControl, text: impl Into<String>) {
    *ctrl.message.lock().unwrap() = text.into();
}

fn download_all(specs: &[DownloadSpec], ctrl: &InstallControl) -> Result<(), String> {
    let total: u64 = specs.iter().map(|s| s.size).sum();
    ctrl.total_bytes.store(total, Ordering::Relaxed);
    let client = reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| format!("HTTP client: {e}"))?;
    let mut base = 0u64;
    for spec in specs {
        set_message(ctrl, format!("Downloading {}…", spec.label));
        if let Some(parent) = spec.dest.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        download_file(&client, spec, base, ctrl)?;
        base += spec.size;
        ctrl.done_bytes.store(base, Ordering::Relaxed);
    }
    Ok(())
}

fn download_file(
    client: &reqwest::blocking::Client,
    spec: &DownloadSpec,
    base: u64,
    ctrl: &InstallControl,
) -> Result<(), String> {
    if let Ok(meta) = fs::metadata(&spec.dest) {
        if meta.len() == spec.size {
            ctrl.done_bytes.store(base + spec.size, Ordering::Relaxed);
            return Ok(());
        }
    }
    let mut part_os = spec.dest.as_os_str().to_os_string();
    part_os.push(".part");
    let part = PathBuf::from(part_os);
    let mut have = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if have > spec.size {
        let _ = fs::remove_file(&part);
        have = 0;
    }
    let mut request = client.get(spec.url);
    if have > 0 {
        request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
    }
    let mut response = request.send().map_err(|e| format!("{}: {e}", spec.label))?;
    let status = response.status();
    let append = have > 0 && status == reqwest::StatusCode::PARTIAL_CONTENT;
    if !append {
        if !status.is_success() {
            return Err(format!("{}: HTTP {status}", spec.label));
        }
        have = 0;
    }
    let mut file = if append {
        OpenOptions::new()
            .append(true)
            .open(&part)
            .map_err(|e| e.to_string())?
    } else {
        File::create(&part).map_err(|e| e.to_string())?
    };
    let mut buf = vec![0u8; 256 * 1024];
    ctrl.done_bytes.store(base + have, Ordering::Relaxed);
    loop {
        let n = response
            .read(&mut buf)
            .map_err(|e| format!("{}: {e}", spec.label))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        have += n as u64;
        ctrl.done_bytes.store(base + have, Ordering::Relaxed);
    }
    drop(file);
    if spec.size > 0 && have != spec.size {
        return Err(format!(
            "{}: download ended at {} of {} bytes",
            spec.label, have, spec.size
        ));
    }
    fs::rename(&part, &spec.dest).map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) fn python3() -> &'static str {
    if Path::new("/usr/bin/python3").is_file() {
        "/usr/bin/python3"
    } else {
        "python3"
    }
}

fn check_python312() -> Result<(), String> {
    let output = Command::new(python3())
        .args([
            "-c",
            "import sys; print(f'{sys.version_info[0]}.{sys.version_info[1]}')",
        ])
        .output()
        .map_err(|e| format!("Python 3 is required for the WD tagger runtime: {e}"))?;
    if !output.status.success() {
        return Err("Python 3 is required for the WD tagger runtime.".to_string());
    }
    let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if version != "3.12" {
        return Err(format!(
            "The WD tagger runtime wheels require Python 3.12 (found {version})."
        ));
    }
    Ok(())
}

fn install_wd(ctrl: &InstallControl) -> Result<(), String> {
    check_python312()?;
    fs::create_dir_all(wd_app_dir()).map_err(|e| e.to_string())?;
    fs::create_dir_all(wd_model_dir()).map_err(|e| e.to_string())?;
    let downloads = wd_app_dir().join("downloads");
    fs::create_dir_all(&downloads).map_err(|e| e.to_string())?;
    fs::write(wd_script_path(), include_str!("../wdtagger.py")).map_err(|e| e.to_string())?;
    let numpy_whl = downloads.join("numpy.whl");
    let ort_whl = downloads.join("onnxruntime.whl");
    let specs = vec![
        DownloadSpec {
            url: NUMPY_URL,
            dest: numpy_whl.clone(),
            size: 16_399_483,
            label: "numpy runtime",
        },
        DownloadSpec {
            url: ONNXRUNTIME_URL,
            dest: ort_whl.clone(),
            size: 27_780_211,
            label: "onnxruntime runtime",
        },
        DownloadSpec {
            url: WD_MODEL_URL,
            dest: wd_model_path(),
            size: 378_536_310,
            label: "WD ViT tagger model",
        },
        DownloadSpec {
            url: WD_TAGS_URL,
            dest: wd_tags_path(),
            size: 308_468,
            label: "WD tagger tag list",
        },
    ];
    download_all(&specs, ctrl)?;
    set_message(ctrl, "Extracting runtime…".to_string());
    let py_dir = wd_py_dir();
    let _ = fs::remove_dir_all(&py_dir);
    fs::create_dir_all(&py_dir).map_err(|e| e.to_string())?;
    extract_wheel(&numpy_whl, &py_dir)?;
    extract_wheel(&ort_whl, &py_dir)?;
    let _ = fs::remove_dir_all(&downloads);
    fs::write(wd_app_dir().join(".installed"), b"").map_err(|e| e.to_string())?;
    Ok(())
}

fn extract_wheel(wheel: &Path, dest: &Path) -> Result<(), String> {
    let output = Command::new(python3())
        .args(["-m", "zipfile", "-e"])
        .arg(wheel)
        .arg(dest)
        .output()
        .map_err(|e| format!("Python zipfile: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "Could not extract {}: {}",
            wheel.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

fn install_gemma(ctrl: &InstallControl) -> Result<(), String> {
    fs::create_dir_all(llama_dir()).map_err(|e| e.to_string())?;
    fs::create_dir_all(gemma_dir()).map_err(|e| e.to_string())?;
    let downloads = llama_dir().join("downloads");
    fs::create_dir_all(&downloads).map_err(|e| e.to_string())?;
    let runtime_tar = downloads.join(format!("llama-{LLAMA_TAG}.tar.gz"));
    let cudart_tar = downloads.join(format!("cudart-{LLAMA_TAG}.tar.gz"));
    let specs = vec![
        DownloadSpec {
            url: LLAMA_RUNTIME_URL,
            dest: runtime_tar.clone(),
            size: LLAMA_RUNTIME_SIZE,
            label: "llama.cpp runtime",
        },
        DownloadSpec {
            url: LLAMA_CUDART_URL,
            dest: cudart_tar.clone(),
            size: LLAMA_CUDART_SIZE,
            label: "CUDA runtime libraries",
        },
        DownloadSpec {
            url: GEMMA_MODEL_URL,
            dest: gemma_model_path(),
            size: GEMMA_MODEL_SIZE,
            label: "Gemma 4 E4B model (IQ2_M quant for 4 GB VRAM)",
        },
        DownloadSpec {
            url: GEMMA_MMPROJ_URL,
            dest: gemma_mmproj_path(),
            size: GEMMA_MMPROJ_SIZE,
            label: "Gemma 4 vision projector",
        },
    ];
    download_all(&specs, ctrl)?;
    set_message(ctrl, "Extracting llama.cpp runtime…".to_string());
    extract_tar_gz(&runtime_tar, &llama_dir(), true)?;
    set_message(ctrl, "Extracting CUDA libraries…".to_string());
    let cuda_dir = llama_dir().join("cuda");
    let _ = fs::remove_dir_all(&cuda_dir);
    fs::create_dir_all(&cuda_dir).map_err(|e| e.to_string())?;
    extract_tar_gz(&cudart_tar, &cuda_dir, true)?;
    let _ = fs::remove_dir_all(&downloads);
    if llama_server_path().is_none() {
        return Err("llama-server was not found in the downloaded runtime.".to_string());
    }
    fs::write(llama_dir().join(".installed"), b"").map_err(|e| e.to_string())?;
    Ok(())
}

pub fn llama_server_path() -> Option<PathBuf> {
    let root = llama_dir();
    for candidate in [
        root.join("llama-server"),
        root.join("bin").join("llama-server"),
    ] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    walkdir::WalkDir::new(&root)
        .max_depth(4)
        .into_iter()
        .flatten()
        .find(|entry| entry.file_type().is_file() && entry.file_name() == "llama-server")
        .map(|entry| entry.path().to_path_buf())
}

pub fn llama_lib_dirs() -> Vec<PathBuf> {
    let root = llama_dir();
    let mut dirs = Vec::new();
    for entry in walkdir::WalkDir::new(&root)
        .max_depth(4)
        .into_iter()
        .flatten()
    {
        if !entry.file_type().is_dir() {
            continue;
        }
        let has_so = fs::read_dir(entry.path())
            .map(|mut it| {
                it.any(|e| {
                    e.ok().is_some_and(|e| {
                        let name = e.file_name().to_string_lossy().into_owned();
                        name.starts_with("lib") && name.contains(".so")
                    })
                })
            })
            .unwrap_or(false);
        if has_so {
            dirs.push(entry.path().to_path_buf());
        }
    }
    if !dirs.contains(&root) {
        dirs.push(root);
    }
    dirs
}

/// Minimal `tar.gz` extractor for the llama.cpp release archives. Handles the
/// regular files, directories and symlinks those archives contain. When
/// `strip_top` is set, the archive's single top-level folder is removed.
fn extract_tar_gz(archive: &Path, dest: &Path, strip_top: bool) -> Result<(), String> {
    let file = File::open(archive).map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(GzDecoder::new(file));
    let mut header = [0u8; 512];
    let mut long_name: Option<String> = None;
    loop {
        match reader.read_exact(&mut header) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(error) => return Err(error.to_string()),
        }
        if header.iter().all(|&b| b == 0) {
            break;
        }
        let mut name = tar_string(&header[0..100]);
        if let Some(long) = long_name.take() {
            name = long;
        }
        let prefix = tar_string(&header[345..500]);
        if !prefix.is_empty() {
            name = format!("{prefix}/{name}");
        }
        let size = parse_tar_size(&header[124..136])?;
        let mode = parse_tar_size(&header[100..108]).unwrap_or(0o644) as u32;
        let typeflag = header[156];
        let linkname = tar_string(&header[157..257]);
        let data_blocks = size.div_ceil(512) * 512;
        if typeflag == b'L' {
            let mut data = vec![0u8; size as usize];
            reader.read_exact(&mut data).map_err(|e| e.to_string())?;
            let text = String::from_utf8_lossy(&data)
                .trim_end_matches('\0')
                .to_string();
            long_name = Some(text);
            let skip = data_blocks - size as u64;
            if skip > 0 {
                io_skip(&mut reader, skip)?;
            }
            continue;
        }
        if matches!(typeflag, b'x' | b'g') {
            io_skip(&mut reader, data_blocks)?;
            continue;
        }
        let mut parts: Vec<&str> = name
            .split('/')
            .filter(|p| !p.is_empty() && *p != ".")
            .collect();
        if parts.iter().any(|p| *p == "..") {
            io_skip(&mut reader, data_blocks)?;
            continue;
        }
        if strip_top && parts.len() > 1 {
            parts.remove(0);
        }
        if parts.is_empty() {
            io_skip(&mut reader, data_blocks)?;
            continue;
        }
        let mut target = dest.to_path_buf();
        for part in &parts {
            target.push(part);
        }
        match typeflag {
            b'5' => {
                // With strip_top, the archive's root folder entry itself has one
                // component and would land as an empty leftover directory.
                if !(strip_top && parts.len() == 1) {
                    fs::create_dir_all(&target).map_err(|e| e.to_string())?;
                }
            }
            b'2' => {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                let _ = fs::remove_file(&target);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::symlink;
                    symlink(&linkname, &target).map_err(|e| e.to_string())?;
                }
            }
            b'0' | 0 => {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                let mut out = File::create(&target).map_err(|e| e.to_string())?;
                let mut remaining = size;
                let mut buf = vec![0u8; 128 * 1024];
                while remaining > 0 {
                    let want = cmp_min(remaining as usize, buf.len());
                    reader
                        .read_exact(&mut buf[..want])
                        .map_err(|e| e.to_string())?;
                    out.write_all(&buf[..want]).map_err(|e| e.to_string())?;
                    remaining -= want as u64;
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = fs::set_permissions(&target, fs::Permissions::from_mode(mode & 0o777));
                }
                let pad = data_blocks - size as u64;
                if pad > 0 {
                    io_skip(&mut reader, pad)?;
                }
                continue;
            }
            _ => {}
        }
        io_skip(&mut reader, data_blocks)?;
    }
    Ok(())
}

fn cmp_min(a: usize, b: usize) -> usize {
    if a < b {
        a
    } else {
        b
    }
}

fn tar_string(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).to_string()
}

pub(super) fn parse_tar_size(bytes: &[u8]) -> Result<u64, String> {
    if bytes.first().is_some_and(|b| b & 0x80 != 0) {
        // GNU base-256 size.
        let mut value = u64::from(bytes[0] & 0x7f);
        for &b in &bytes[1..] {
            value = value
                .checked_mul(256)
                .and_then(|v| v.checked_add(u64::from(b)))
                .ok_or_else(|| "tar size overflow".to_string())?;
        }
        return Ok(value);
    }
    let text = tar_string(bytes);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(trimmed, 8).map_err(|_| format!("invalid tar size {trimmed:?}"))
}

fn io_skip(reader: &mut impl Read, mut n: u64) -> Result<(), String> {
    let mut buf = [0u8; 8192];
    while n > 0 {
        let want = cmp_min(n as usize, buf.len());
        reader
            .read_exact(&mut buf[..want])
            .map_err(|e| e.to_string())?;
        n -= want as u64;
    }
    Ok(())
}
