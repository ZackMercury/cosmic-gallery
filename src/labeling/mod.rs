//! Local search engines: installation, media labeling and the label store.
//!
//! Engines live under `~/.cosmic-gallery`:
//! - `apps/wdtagger`: bundled Python worker script, onnxruntime + numpy wheels
//! - `apps/llama.cpp`: llama.cpp runtime and its CUDA libraries
//! - `models/wdtagger`: WD ViT Tagger v3 ONNX model and tag list
//! - `models/gemma4b`: Gemma 4 E4B GGUF quant and multimodal projector
//! - `labels.jsonl`: append-only tag records used by the search sidebar
//!
//! The directory can be overridden with `COSMIC_GALLERY_DATA_DIR` (used by
//! the headless smoke tests so they do not touch a real installation).

mod control;
mod install;
mod locations;
mod runner;
mod store;
mod tags;

#[allow(unused_imports)]
pub use control::{
    is_active, progress_fraction, run_state_code, state_from_code, LabelControl, VideoPolicy,
};
pub use install::{engine_label, install, installed, InstallControl};
#[allow(unused_imports)]
pub use locations::{apps_dir, data_dir, labels_path, logs_dir, models_dir};
pub use runner::run_worker;
pub use store::{clear_labels, read_label_entries, update_label_times, LabelEntry};
#[allow(unused_imports)]
pub use tags::parse_tags;

#[cfg(test)]
use install::parse_tar_size;
#[cfg(test)]
use runner::{combine_tags, encode_label_jpeg, needs_labeling};
#[cfg(test)]
use store::LabelRecord;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::LabelRunState;
    use crate::config::SearchEngine;
    use crate::decode;
    use crate::media::MediaItem;
    use std::collections::HashMap;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::Ordering;
    use std::sync::Arc;

    use super::{
        combine_tags, encode_label_jpeg, install, installed, labels_path, needs_labeling,
        parse_tags, parse_tar_size, run_worker, InstallControl, LabelControl, LabelRecord,
        VideoPolicy,
    };

    #[test]
    fn parses_clean_gemma_tags() {
        assert_eq!(
            parse_tags("Sunset, beach, orange sky, ocean waves"),
            vec!["sunset", "beach", "orange sky", "ocean waves"]
        );
    }

    #[test]
    fn gemma_tags_strip_quotes_and_dedupe() {
        let tags = parse_tags("`dog`, \"cat\", dog, 1. red car");
        assert_eq!(tags, vec!["dog", "cat", "red car"]);
    }

    #[test]
    fn tar_size_accepts_octal_and_base256() {
        assert_eq!(parse_tar_size(b"00000000120\0").unwrap(), 80);
        let mut base = [0u8; 12];
        base[0] = 0x80;
        base[11] = 5;
        assert_eq!(parse_tar_size(&base).unwrap(), 5);
    }

    #[test]
    fn needs_labeling_skips_matching_records_and_rechecks_videos() {
        use std::path::PathBuf;
        let item = |is_video| MediaItem {
            path: PathBuf::from("/x/a"),
            is_video,
            mtime: 10,
            size: 20,
            wall: 0,
        };
        let mut labeled = HashMap::new();
        assert!(needs_labeling(&item(false), &labeled, "first"));
        labeled.insert("/x/a".into(), (10, 20, "first".to_string()));
        assert!(!needs_labeling(&item(false), &labeled, "sample:5:8"));
        assert!(!needs_labeling(&item(true), &labeled, "first"));
        assert!(needs_labeling(&item(true), &labeled, "sample:5:8"));
        labeled.insert("/x/a".into(), (11, 20, "first".to_string()));
        assert!(needs_labeling(&item(false), &labeled, "first"));
    }

    #[test]
    fn combine_tags_orders_by_frame_count() {
        let lists = vec![
            vec!["cat".to_string(), "sofa".to_string()],
            vec!["cat".to_string(), "window".to_string()],
        ];
        assert_eq!(combine_tags(lists), vec!["cat", "sofa", "window"]);
    }

    #[test]
    fn state_codes_round_trip() {
        for state in [
            LabelRunState::Idle,
            LabelRunState::Running,
            LabelRunState::Paused,
            LabelRunState::Stopped,
        ] {
            assert_eq!(state_from_code(run_state_code(state)), state);
        }
    }

    #[test]
    fn jpeg_encoder_blends_alpha_on_white() {
        let tile = decode::Tile {
            width: 1,
            height: 1,
            rgba: vec![0, 0, 0, 0],
        };
        let bytes = encode_label_jpeg(&tile).unwrap();
        assert!(bytes.len() > 4);
        assert_eq!(&bytes[..2], &[0xff, 0xd8]);
    }

    fn smoke_image_item() -> MediaItem {
        let path = std::env::var("SMOKE_IMAGE")
            .map(PathBuf::from)
            .expect("set SMOKE_IMAGE to a test photo for smoke tests");
        let meta = fs::metadata(&path).expect("smoke image exists");
        let size = meta.len();
        MediaItem {
            path,
            is_video: false,
            mtime: 0,
            size,
            wall: 0,
        }
    }

    fn run_smoke(engine: SearchEngine) {
        if std::env::var_os("COSMIC_GALLERY_DATA_DIR").is_none() {
            panic!("set COSMIC_GALLERY_DATA_DIR to a temporary folder before this test");
        }
        let ctrl = InstallControl::default();
        install(engine, &ctrl).expect("install engine");
        assert!(installed(engine), "engine should report installed");
        let item = smoke_image_item();
        let control = Arc::new(LabelControl::new(1, LabelRunState::Running));
        control.alive.store(true, Ordering::Relaxed);
        run_worker(
            engine,
            vec![item.clone()],
            Arc::clone(&control),
            VideoPolicy::default(),
        );
        assert_eq!(
            control.state(),
            LabelRunState::Idle,
            "error: {:?}",
            control.error()
        );
        let text = fs::read_to_string(labels_path()).expect("labels file");
        let last = text.lines().last().expect("one record");
        let record: LabelRecord = serde_json::from_str(last).expect("record json");
        assert_eq!(record.engine, engine);
        assert_eq!(record.path, item.path.to_string_lossy());
        assert!(!record.tags.is_empty(), "no tags generated: {last}");
        println!("tags: {:?}", record.tags);
    }

    #[test]
    #[ignore]
    fn smoke_wd_install_and_label() {
        run_smoke(SearchEngine::WaifuDiffusion);
    }

    #[test]
    #[ignore]
    fn smoke_gemma_install_and_label() {
        run_smoke(SearchEngine::Gemma4B);
    }
}
