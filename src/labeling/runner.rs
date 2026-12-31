//! Labeling worker and the two engine runners (WD Python process, Gemma llama.cpp server).

use super::control::*;
use super::install::{engine_label, installed, llama_lib_dirs, llama_server_path, python3};
use super::locations::*;
use super::store::{append_record, labeled_files, LabelRecord};
use super::tags::{normalize_tag, parse_tags};
use crate::config::{LabelRunState, SearchEngine};
use crate::decode::{self, LabelFit};
use crate::media::MediaItem;
use base64::Engine as _;
use image::ImageEncoder;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Runs one labeling job from start to finish on a blocking thread.
pub fn run_worker(
    engine: SearchEngine,
    items: Vec<MediaItem>,
    ctrl: Arc<LabelControl>,
    video: VideoPolicy,
) {
    let result = run_worker_inner(engine, &items, &ctrl, video);
    if let Err(error) = result {
        if !ctrl.is_stopping() {
            fail_job(&ctrl, error);
        }
    } else if !ctrl.is_stopping() {
        ctrl.set_state(LabelRunState::Idle);
    }
    if let Ok(mut current) = ctrl.current.lock() {
        current.clear();
    }
    ctrl.alive.store(false, Ordering::Relaxed);
}

fn wait_turn(ctrl: &LabelControl) -> bool {
    loop {
        if ctrl.is_stopping() {
            return false;
        }
        match ctrl.state() {
            LabelRunState::Running => return true,
            LabelRunState::Paused => std::thread::sleep(Duration::from_millis(100)),
            _ => return false,
        }
    }
}

fn run_worker_inner(
    engine: SearchEngine,
    items: &[MediaItem],
    ctrl: &LabelControl,
    video: VideoPolicy,
) -> Result<(), String> {
    if !installed(engine) {
        return Err(format!(
            "The search engine '{}' is not installed.",
            engine_label(engine)
        ));
    }
    let labeled = labeled_files(engine);
    let policy_sig = video.signature();
    let todo: Vec<MediaItem> = items
        .iter()
        .filter(|item| needs_labeling(item, &labeled, &policy_sig))
        .cloned()
        .collect();
    ctrl.total.store(items.len(), Ordering::Relaxed);
    ctrl.done
        .store(items.len().saturating_sub(todo.len()), Ordering::Relaxed);
    ctrl.failed.store(0, Ordering::Relaxed);
    *ctrl.error.lock().unwrap() = None;
    if todo.is_empty() {
        return Ok(());
    }
    let path = labels_path();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    let mut writer = BufWriter::new(file);
    match engine {
        SearchEngine::WaifuDiffusion => run_wd(&todo, ctrl, &mut writer, video),
        SearchEngine::Gemma4B => run_gemma(&todo, ctrl, &mut writer, video),
        SearchEngine::None => Err("No search engine selected.".to_string()),
    }
}

/// Union of per-frame tag lists. Tags found in more frames come first; ties
/// keep their first-seen order.
pub(super) fn combine_tags(lists: Vec<Vec<String>>) -> Vec<String> {
    let mut order: Vec<String> = Vec::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    for list in lists {
        let mut seen: HashSet<String> = HashSet::new();
        for tag in list {
            if tag.is_empty() || !seen.insert(tag.clone()) {
                continue;
            }
            if !counts.contains_key(&tag) {
                order.push(tag.clone());
            }
            *counts.entry(tag).or_insert(0) += 1;
        }
    }
    order.sort_by(|a, b| counts[b].cmp(&counts[a]));
    order.truncate(60);
    order
}

/// True when `item` still needs a label record for the engine/policy: no record
/// for its current mtime and size, or a video whose sampling policy changed.
pub(super) fn needs_labeling(
    item: &MediaItem,
    labeled: &HashMap<String, (i64, u64, String)>,
    policy_sig: &str,
) -> bool {
    let path = item.path.to_string_lossy().to_string();
    match labeled.get(&path) {
        Some((mtime, size, old_policy)) if *mtime == item.mtime && *size == item.size => {
            item.is_video && old_policy != policy_sig
        }
        _ => true,
    }
}

pub(super) fn record_for(
    item: &MediaItem,
    engine: SearchEngine,
    tags: Vec<String>,
    video_policy: &str,
) -> LabelRecord {
    LabelRecord {
        path: item.path.to_string_lossy().to_string(),
        mtime: item.mtime,
        size: item.size,
        engine,
        tags,
        video_policy: video_policy.to_string(),
    }
}

fn current_name(item: &MediaItem) -> String {
    item.path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| item.path.to_string_lossy().into_owned())
}

fn rgba_to_rgb_on_white(tile: &decode::Tile) -> Vec<u8> {
    let pixels = (tile.width * tile.height) as usize;
    let mut out = Vec::with_capacity(pixels * 3);
    for chunk in tile.rgba.chunks_exact(4) {
        let a = u32::from(chunk[3]);
        for c in 0..3 {
            let blended = u32::from(chunk[c]) * a + 255 * (255 - a);
            out.push((blended / 255) as u8);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// WD WaifuDiffusion tagger (persistent Python/onnxruntime worker)

struct WdProcess {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    log_path: PathBuf,
}

impl WdProcess {
    fn spawn() -> Result<Self, String> {
        fs::create_dir_all(logs_dir()).map_err(|e| e.to_string())?;
        let log_path = logs_dir().join("wdtagger.log");
        let log = File::create(&log_path).map_err(|e| e.to_string())?;
        let log_err = log.try_clone().map_err(|e| e.to_string())?;
        let mut child = Command::new(python3())
            .arg(wd_script_path())
            .arg(wd_model_path())
            .arg(wd_tags_path())
            .env("PYTHONPATH", wd_py_dir())
            .env("PYTHONNOUSERSITE", "1")
            .env("OMP_NUM_THREADS", "4")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(log_err))
            .spawn()
            .map_err(|e| format!("Could not start the WD tagger: {e}"))?;
        let stdin = child.stdin.take().ok_or("WD tagger stdin unavailable")?;
        let stdout = child.stdout.take().ok_or("WD tagger stdout unavailable")?;
        Ok(Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
            log_path,
        })
    }

    fn log_tail(&self) -> String {
        let text = fs::read_to_string(&self.log_path).unwrap_or_default();
        let trimmed = text.trim();
        let start = trimmed.len().saturating_sub(1200);
        trimmed[start..].to_string()
    }

    fn infer(&mut self, side: u32, rgb: &[u8]) -> Result<Vec<String>, String> {
        writeln!(self.stdin, "{side} {side}").map_err(|e| e.to_string())?;
        self.stdin.write_all(rgb).map_err(|e| e.to_string())?;
        self.stdin.flush().map_err(|e| e.to_string())?;
        let mut line = String::new();
        let n = self
            .stdout
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        if n == 0 {
            let status = self
                .child
                .try_wait()
                .ok()
                .flatten()
                .map(|s| s.to_string())
                .unwrap_or_else(|| "still running".to_string());
            return Err(format!(
                "WD tagger stopped unexpectedly ({status}): {}",
                self.log_tail()
            ));
        }
        #[derive(Deserialize)]
        struct Response {
            #[serde(default)]
            tags: Vec<(String, f32)>,
            #[serde(default)]
            rating: Option<String>,
            #[serde(default)]
            error: Option<String>,
        }
        let response: Response =
            serde_json::from_str(line.trim()).map_err(|e| format!("WD tagger reply: {e}"))?;
        if let Some(error) = response.error {
            return Err(error);
        }
        let _ = response.rating;
        Ok(response
            .tags
            .into_iter()
            .map(|(name, _score)| normalize_tag(&name))
            .filter(|tag| !tag.is_empty())
            .collect())
    }
}

impl Drop for WdProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const WD_SIDE: u32 = 448;

fn run_wd(
    todo: &[MediaItem],
    ctrl: &LabelControl,
    writer: &mut BufWriter<File>,
    video: VideoPolicy,
) -> Result<(), String> {
    let mut process = WdProcess::spawn()?;
    let policy = video.signature();
    for item in todo {
        if !wait_turn(ctrl) {
            return Ok(());
        }
        *ctrl.current.lock().unwrap() = current_name(item);
        let tiles = decode::label_tiles(item, WD_SIDE, LabelFit::Pad, video.sample);
        let mut tag_lists = Vec::new();
        let mut all_failed = tiles.is_empty();
        for tile in &tiles {
            if !wait_turn(ctrl) {
                return Ok(());
            }
            let rgb = rgba_to_rgb_on_white(tile);
            match process.infer(WD_SIDE, &rgb) {
                Ok(tags) => {
                    all_failed = false;
                    tag_lists.push(tags);
                }
                Err(error) => {
                    // A per-file decode/model error skips that frame; a dead
                    // process makes the next call fail too, which still ends
                    // the job with the error visible in Settings.
                    if process.child.try_wait().ok().flatten().is_some() {
                        return Err(error);
                    }
                }
            }
        }
        if all_failed {
            ctrl.failed.fetch_add(1, Ordering::Relaxed);
        }
        if ctrl.is_stopping() {
            return Ok(());
        }
        let tags = combine_tags(tag_lists);
        append_record(
            writer,
            &record_for(item, SearchEngine::WaifuDiffusion, tags, &policy),
        )?;
        ctrl.done.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Gemma 4 E4B via llama.cpp

struct GemmaServer {
    child: Child,
    port: u16,
    log_path: PathBuf,
}

impl GemmaServer {
    fn start() -> Result<Self, String> {
        let Some(binary) = llama_server_path() else {
            return Err("llama-server is not installed.".to_string());
        };
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0")
                .map_err(|e| format!("Could not find a free port: {e}"))?;
            listener.local_addr().map_err(|e| e.to_string())?.port()
        };
        fs::create_dir_all(logs_dir()).map_err(|e| e.to_string())?;
        let log_path = logs_dir().join("gemma-server.log");
        let log = File::create(&log_path).map_err(|e| e.to_string())?;
        let log_err = log.try_clone().map_err(|e| e.to_string())?;
        let threads = std::thread::available_parallelism()
            .map(|n| (n.get() / 2).max(1))
            .unwrap_or(4);
        let lib_dirs = llama_lib_dirs();
        let mut ld = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
        let joined = lib_dirs
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(":");
        if !joined.is_empty() {
            if !ld.is_empty() {
                ld.push(':');
            }
            ld.push_str(&joined);
        }
        let mut command = Command::new(&binary);
        command
            .arg("-m")
            .arg(gemma_model_path())
            .arg("--mmproj")
            .arg(gemma_mmproj_path())
            .arg("--host")
            .arg("127.0.0.1")
            .arg("--port")
            .arg(port.to_string())
            .arg("-c")
            .arg("4096")
            .arg("--flash-attn")
            .arg("on")
            .arg("--cache-type-k")
            .arg("q8_0")
            .arg("--cache-type-v")
            .arg("q8_0")
            .arg("--fit")
            .arg("on")
            .arg("--fit-target")
            .arg("512")
            .arg("--reasoning")
            .arg("off")
            .arg("--no-webui")
            .arg("-t")
            .arg(threads.to_string())
            .env("LD_LIBRARY_PATH", ld)
            .stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(log_err));
        // On a 4 GB card the vision projector must stay in RAM, leaving the
        // small quant and its KV cache on the GPU.
        if total_vram_mb().is_some_and(|mb| mb < 4600) {
            command.arg("--no-mmproj-offload");
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            unsafe {
                command.pre_exec(|| {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                    Ok(())
                });
            }
        }
        let child = command
            .spawn()
            .map_err(|e| format!("Could not start llama-server: {e}"))?;
        let mut server = Self {
            child,
            port,
            log_path,
        };
        server.wait_ready()?;
        Ok(server)
    }

    fn log_tail(&self) -> String {
        let text = fs::read_to_string(&self.log_path).unwrap_or_default();
        let trimmed = text.trim();
        let start = trimmed.len().saturating_sub(2000);
        trimmed[start..].to_string()
    }

    fn wait_ready(&mut self) -> Result<(), String> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .map_err(|e| e.to_string())?;
        let url = format!("http://127.0.0.1:{}/health", self.port);
        let deadline = Instant::now() + Duration::from_secs(240);
        loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                return Err(format!(
                    "llama-server exited during startup ({status}): {}",
                    self.log_tail()
                ));
            }
            if let Ok(response) = client.get(&url).send() {
                if response.status().is_success() {
                    return Ok(());
                }
            }
            if Instant::now() >= deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                return Err(format!(
                    "llama-server did not become ready: {}",
                    self.log_tail()
                ));
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    fn infer(&self, client: &reqwest::blocking::Client, jpeg: &[u8]) -> Result<String, String> {
        let encoded = base64::engine::general_purpose::STANDARD.encode(jpeg);
        let body = serde_json::json!({
            "model": "local",
            "messages": [{
                "role": "user",
                "content": [
                    {"type": "image_url", "image_url": {"url": format!("data:image/jpeg;base64,{encoded}")}},
                    {"type": "text", "text": LABEL_PROMPT}
                ]
            }],
            "temperature": 0.2,
            "top_p": 0.9,
            "max_tokens": 160,
            "stream": false
        });
        let url = format!("http://127.0.0.1:{}/v1/chat/completions", self.port);
        let response = client
            .post(&url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_string())
            .send()
            .map_err(|e| format!("Gemma request failed: {e}"))?;
        let status = response.status();
        let text = response.text().map_err(|e| e.to_string())?;
        if !status.is_success() {
            let short: String = text.chars().take(500).collect();
            return Err(format!("Gemma request failed (HTTP {status}): {short}"));
        }
        let value: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("Gemma reply: {e}"))?;
        let content = value["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or("")
            .to_string();
        Ok(content)
    }
}

impl Drop for GemmaServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const LABEL_PROMPT: &str = "You are labeling photos for a local search engine. Describe this image with 5 to 15 short, lowercase search tags separated by commas. Cover the main subjects, objects, people, actions, setting, colors and mood. Use single words or two-word phrases. Do not include explanations, numbering, or quotes. Return only the comma-separated tags.";

const GEMMA_SIDE: u32 = 512;

fn total_vram_mb() -> Option<u64> {
    let output = Command::new("nvidia-smi")
        .args(["--query-gpu=memory.total", "--format=csv,noheader,nounits"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()?
        .trim()
        .parse::<u64>()
        .ok()
}

pub(super) fn encode_label_jpeg(tile: &decode::Tile) -> Result<Vec<u8>, String> {
    let rgb: Vec<u8> = tile
        .rgba
        .chunks_exact(4)
        .flat_map(|p| {
            let a = u32::from(p[3]);
            (0..3).map(move |c| {
                ((u64::from(p[c]) * u64::from(a) + 255 * u64::from(255 - p[3])) / 255) as u8
            })
        })
        .collect();
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 85)
        .write_image(
            &rgb,
            tile.width,
            tile.height,
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

fn run_gemma(
    todo: &[MediaItem],
    ctrl: &LabelControl,
    writer: &mut BufWriter<File>,
    video: VideoPolicy,
) -> Result<(), String> {
    let mut server = GemmaServer::start()?;
    let policy = video.signature();
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(300))
        .connect_timeout(Duration::from_secs(5))
        .build()
        .map_err(|e| e.to_string())?;
    for item in todo {
        if !wait_turn(ctrl) {
            return Ok(());
        }
        *ctrl.current.lock().unwrap() = current_name(item);
        let tiles = decode::label_tiles(item, GEMMA_SIDE, LabelFit::Crop, video.sample);
        if tiles.is_empty() {
            ctrl.failed.fetch_add(1, Ordering::Relaxed);
        }
        let mut tag_lists = Vec::new();
        for tile in &tiles {
            if !wait_turn(ctrl) {
                return Ok(());
            }
            let jpeg = encode_label_jpeg(tile)?;
            match server.infer(&client, &jpeg) {
                Ok(content) => tag_lists.push(parse_tags(&content)),
                Err(error) => {
                    if server.child.try_wait().ok().flatten().is_some() {
                        return Err(format!("{error}; {}", server.log_tail()));
                    }
                    return Err(error);
                }
            }
        }
        if ctrl.is_stopping() {
            return Ok(());
        }
        let tags = combine_tags(tag_lists);
        append_record(
            writer,
            &record_for(item, SearchEngine::Gemma4B, tags, &policy),
        )?;
        ctrl.done.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}
