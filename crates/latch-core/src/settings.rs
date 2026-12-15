//! Application settings, profile paths, and recent project history.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug)]
pub struct Paths {
    pub config: PathBuf,
    pub events_log: PathBuf,
}

impl Paths {
    pub fn get() -> Self {
        if let Ok(dir) = std::env::var("LATCH_PROFILE_DIR")
            && !dir.trim().is_empty()
        {
            let base = PathBuf::from(dir);
            return Self {
                config: base.join("settings.json"),
                events_log: base.join("events.jsonl"),
            };
        }
        let cfg = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("latch")
            .join("settings.json");
        let data = dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("latch")
            .join("events.jsonl");
        Self {
            config: cfg,
            events_log: data,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub width: f32,
    pub height: f32,
    pub theme: String,
    pub scheme: String,
    pub accent: String,
    pub apply_to_all: bool,
    pub recent_files: Vec<PathBuf>,
    pub assistant_provider: String,
    pub assistant_model: String,
    pub assistant_address: String,
    pub assistant_auto: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            width: 1280.0,
            height: 820.0,
            theme: "sedge".to_string(),
            scheme: "system".to_string(),
            accent: String::new(),
            apply_to_all: true,
            recent_files: Vec::new(),
            assistant_provider: String::new(),
            assistant_model: String::new(),
            assistant_address: String::new(),
            assistant_auto: false,
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }

    pub fn push_recent(&mut self, file: &Path) {
        self.recent_files.retain(|p| p != file);
        self.recent_files.insert(0, file.to_path_buf());
        if self.recent_files.len() > 10 {
            self.recent_files.truncate(10);
        }
    }
}
