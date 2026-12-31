//! Shared labeling install/job controls and persistent run-state codes.

use crate::config::{LabelRunState, VideoLabelMode};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::Mutex;

// Labeling job shared state

pub const STATE_IDLE: u8 = 0;
pub const STATE_RUNNING: u8 = 1;
pub const STATE_PAUSED: u8 = 2;
pub const STATE_STOPPED: u8 = 3;

pub fn run_state_code(state: LabelRunState) -> u8 {
    match state {
        LabelRunState::Idle => STATE_IDLE,
        LabelRunState::Running => STATE_RUNNING,
        LabelRunState::Paused => STATE_PAUSED,
        LabelRunState::Stopped => STATE_STOPPED,
    }
}

pub fn state_from_code(code: u8) -> LabelRunState {
    match code {
        STATE_RUNNING => LabelRunState::Running,
        STATE_PAUSED => LabelRunState::Paused,
        STATE_STOPPED => LabelRunState::Stopped,
        _ => LabelRunState::Idle,
    }
}

/// Live state of the current labeling job, shared with the background worker.
pub struct LabelControl {
    pub id: u64,
    state: AtomicU8,
    stop: AtomicBool,
    pub alive: AtomicBool,
    pub done: AtomicUsize,
    pub total: AtomicUsize,
    pub failed: AtomicUsize,
    pub(super) current: Mutex<String>,
    pub(super) error: Mutex<Option<String>>,
}

impl LabelControl {
    pub fn new(id: u64, state: LabelRunState) -> Self {
        Self {
            id,
            state: AtomicU8::new(run_state_code(state)),
            stop: AtomicBool::new(false),
            alive: AtomicBool::new(false),
            done: AtomicUsize::new(0),
            total: AtomicUsize::new(0),
            failed: AtomicUsize::new(0),
            current: Mutex::new(String::new()),
            error: Mutex::new(None),
        }
    }
    pub fn state(&self) -> LabelRunState {
        state_from_code(self.state.load(Ordering::Relaxed))
    }
    pub fn set_state(&self, state: LabelRunState) {
        self.state.store(run_state_code(state), Ordering::Relaxed);
    }
    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.set_state(LabelRunState::Stopped);
    }
    pub fn is_stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
    pub fn current(&self) -> String {
        self.current.lock().map(|c| c.clone()).unwrap_or_default()
    }
    pub fn error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|e| e.clone())
    }
}

/// Whether labeling should show the top progress bar.
pub fn is_active(state: LabelRunState) -> bool {
    matches!(state, LabelRunState::Running | LabelRunState::Paused)
}

pub fn progress_fraction(ctrl: &LabelControl) -> f32 {
    let done = ctrl.done.load(Ordering::Relaxed);
    let total = ctrl.total.load(Ordering::Relaxed);
    if total == 0 {
        0.0
    } else {
        (done as f32 / total as f32).clamp(0.0, 1.0)
    }
}

/// Marks the control as stopped because of a fatal error.
pub(super) fn fail_job(ctrl: &LabelControl, message: String) {
    *ctrl.error.lock().unwrap() = Some(message);
    ctrl.set_state(LabelRunState::Stopped);
}

/// Video labeling policy handed to a worker when it starts.
#[derive(Clone, Copy, Debug, Default)]
pub struct VideoPolicy {
    /// `Some((seconds, max_frames))` to sample multiple frames; `None` for a
    /// single frame around one second in.
    pub sample: Option<(u32, u32)>,
}

impl VideoPolicy {
    pub fn from_settings(mode: VideoLabelMode, secs: u32, max_frames: u32) -> Self {
        Self {
            sample: (mode == VideoLabelMode::SampleFrames).then_some((secs, max_frames)),
        }
    }

    /// String stored in label records so changing the policy re-labels videos.
    pub fn signature(&self) -> String {
        match self.sample {
            None => "first".to_string(),
            Some((secs, max_frames)) => format!("sample:{secs}:{max_frames}"),
        }
    }
}
