//! Paths for label engines, models and the label store.

use std::path::PathBuf;

pub fn data_dir() -> PathBuf {
    crate::paths::data_dir()
}

pub fn apps_dir() -> PathBuf {
    data_dir().join("apps")
}

pub fn models_dir() -> PathBuf {
    data_dir().join("models")
}

pub fn logs_dir() -> PathBuf {
    data_dir().join("logs")
}

pub fn wd_app_dir() -> PathBuf {
    apps_dir().join("wdtagger")
}

pub fn wd_py_dir() -> PathBuf {
    wd_app_dir().join("py")
}

pub fn wd_script_path() -> PathBuf {
    wd_app_dir().join("wdtagger.py")
}

pub fn wd_model_dir() -> PathBuf {
    models_dir().join("wdtagger")
}

pub fn wd_model_path() -> PathBuf {
    wd_model_dir().join("model.onnx")
}

pub fn wd_tags_path() -> PathBuf {
    wd_model_dir().join("selected_tags.csv")
}

pub fn llama_dir() -> PathBuf {
    apps_dir().join("llama.cpp")
}

pub fn gemma_dir() -> PathBuf {
    models_dir().join("gemma4b")
}

pub fn gemma_model_path() -> PathBuf {
    gemma_dir().join("gemma-4-E4B-it-UD-IQ2_M.gguf")
}

pub fn gemma_mmproj_path() -> PathBuf {
    gemma_dir().join("mmproj-F16.gguf")
}

pub fn labels_path() -> PathBuf {
    data_dir().join("labels.jsonl")
}
