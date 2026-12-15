//! Event capture log and dead-letter store with optional JSONL persistence.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

pub const MAX_LOG_EVENTS: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VerifyStatus {
    Skipped,
    Valid,
    Failed,
}

impl VerifyStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Skipped => "Unsigned",
            Self::Valid => "Verified",
            Self::Failed => "Bad signature",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FilterStatus {
    Skipped,
    Matched,
    Rejected,
}

impl FilterStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Skipped => "No filter",
            Self::Matched => "Matched",
            Self::Rejected => "Filtered out",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryRecord {
    pub destination_id: String,
    pub destination_name: String,
    pub url: String,
    pub attempts: u32,
    pub status_code: Option<u16>,
    pub success: bool,
    pub latency_ms: u64,
    pub response_preview: String,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventRecord {
    pub id: String,
    pub received_at: String,
    pub method: String,
    pub path: String,
    pub route_id: Option<String>,
    pub route_name: String,
    pub headers: BTreeMap<String, String>,
    pub raw_body: String,
    pub transformed_body: Option<String>,
    pub verify_status: VerifyStatus,
    pub verify_detail: String,
    pub filter_status: FilterStatus,
    pub filter_detail: String,
    pub is_duplicate: bool,
    pub is_test: bool,
    pub response_status: u16,
    pub total_latency_ms: u64,
    pub deliveries: Vec<DeliveryRecord>,
    pub dead_letter: bool,
}

#[derive(Default)]
struct StoreInner {
    events: Vec<EventRecord>,
    persist_path: Option<PathBuf>,
}

#[derive(Clone, Default)]
pub struct EventStore {
    inner: Arc<RwLock<StoreInner>>,
}

impl EventStore {
    pub fn in_memory() -> Self {
        Self::default()
    }

    pub fn with_file(path: PathBuf) -> Self {
        let mut events = Vec::new();
        if path.exists()
            && let Ok(file) = std::fs::File::open(&path)
        {
            let reader = BufReader::new(file);
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(rec) = serde_json::from_str::<EventRecord>(trimmed) {
                    events.push(rec);
                }
            }
            if events.len() > MAX_LOG_EVENTS {
                let drain = events.len() - MAX_LOG_EVENTS;
                events.drain(0..drain);
            }
            events.reverse();
        }
        Self {
            inner: Arc::new(RwLock::new(StoreInner {
                events,
                persist_path: Some(path),
            })),
        }
    }

    pub fn push(&self, record: EventRecord) {
        let persist = {
            let mut guard = self.inner.write().expect("event store poisoned");
            guard.events.insert(0, record.clone());
            if guard.events.len() > MAX_LOG_EVENTS {
                guard.events.truncate(MAX_LOG_EVENTS);
            }
            guard.persist_path.clone()
        };
        if let Some(path) = persist {
            let _ = append_jsonl(&path, &record);
        }
    }

    pub fn list(&self) -> Vec<EventRecord> {
        self.inner.read().expect("event store poisoned").events.clone()
    }

    pub fn get(&self, id: &str) -> Option<EventRecord> {
        self.inner
            .read()
            .expect("event store poisoned")
            .events
            .iter()
            .find(|e| e.id == id)
            .cloned()
    }

    pub fn len(&self) -> usize {
        self.inner.read().expect("event store poisoned").events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn route_stats(&self, route_id: &str) -> (usize, usize) {
        let guard = self.inner.read().expect("event store poisoned");
        let mut total = 0;
        let mut failed = 0;
        for ev in &guard.events {
            if ev.route_id.as_deref() == Some(route_id) {
                total += 1;
                if ev.dead_letter || ev.verify_status == VerifyStatus::Failed {
                    failed += 1;
                }
            }
        }
        (total, failed)
    }

    pub fn dead_letter_count(&self) -> usize {
        self.inner
            .read()
            .expect("event store poisoned")
            .events
            .iter()
            .filter(|e| e.dead_letter)
            .count()
    }

    pub fn clear(&self) {
        let persist = {
            let mut guard = self.inner.write().expect("event store poisoned");
            guard.events.clear();
            guard.persist_path.clone()
        };
        if let Some(path) = persist
            && path.exists()
        {
            let _ = std::fs::write(path, "");
        }
    }
}

fn append_jsonl(path: &Path, record: &EventRecord) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    let line = serde_json::to_string(record).unwrap_or_default();
    writeln!(file, "{line}")
}
