//! Sedge AI Assistant pane for Latch: matches the shared Sedge Suite Assistant (Bramble,
//! Dais, Folio) with Claude, ChatGPT, Gemini, Kimi, and local/custom OpenAI-compatible services
//! (such as Ollama).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::{CornerRadius, Margin, RichText, ScrollArea, Stroke, Ui, Vec2};
use sedge_kit::{self as kit, icons};
use serde_json::{Value, json};

use crate::app::LatchApp;
use crate::assistant_tools;

const DEFAULT_CLAUDE_MODEL: &str = "claude-opus-5-5";
const MAX_STEPS: usize = 20;
const KEY_FILE: &str = "assistant-key";
const LOCAL_ADDRESS: &str = "http://localhost:11434/v1";

struct Preset {
    id: &'static str,
    name: &'static str,
    address: &'static str,
    model: &'static str,
    key_file: &'static str,
    company: &'static str,
    models: &'static [(&'static str, &'static str)],
}

const CLAUDE_MODELS: [(&str, &str); 4] = [
    ("claude-opus-5-5", "Claude Opus 5.5"),
    ("claude-sonnet-5-5", "Claude Sonnet 5.5"),
    ("claude-haiku-5-5", "Claude Haiku 5.5"),
    ("claude-fable-5-2", "Claude Fable 5.2"),
];

const PRESETS: [Preset; 4] = [
    Preset {
        id: "openai",
        name: "ChatGPT",
        address: "https://api.openai.com/v1",
        model: "gpt-5.5",
        key_file: "assistant-key-openai",
        company: "OpenAI",
        models: &[
            ("gpt-5.5", "GPT-5.5"),
            ("gpt-6.2-sol", "GPT-6.2 Sol"),
            ("gpt-6.2-astra", "GPT-6.2 Astra"),
        ],
    },
    Preset {
        id: "gemini",
        name: "Gemini",
        address: "https://generativelanguage.googleapis.com/v1beta/openai",
        model: "gemini-3-flash-preview",
        key_file: "assistant-key-gemini",
        company: "Google",
        models: &[
            ("gemini-3-flash-preview", "Gemini 3 Flash"),
            ("gemini-3.5-flash", "Gemini 3.5 Flash"),
        ],
    },
    Preset {
        id: "kimi",
        name: "Kimi",
        address: "https://api.moonshot.ai/v1",
        model: "kimi-k3",
        key_file: "assistant-key-kimi",
        company: "Moonshot AI",
        models: &[
            ("kimi-k3", "Kimi K3"),
            ("kimi-k2.7-code", "Kimi K2.7 Code"),
        ],
    },
    Preset {
        id: "other",
        name: "Other",
        address: "",
        model: "",
        key_file: "assistant-key-other",
        company: "",
        models: &[],
    },
];

fn preset(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

fn claude_model(app: &LatchApp) -> &str {
    let m = app.settings.assistant_model.trim();
    if m.starts_with("claude-") {
        m
    } else {
        DEFAULT_CLAUDE_MODEL
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Service {
    #[default]
    Claude,
    Other {
        provider: &'static str,
        address: String,
        model: String,
    },
}

impl Service {
    fn of(app: &LatchApp) -> Self {
        match preset(&app.settings.assistant_provider) {
            Some(p) => Self::Other {
                provider: p.id,
                address: if p.address.is_empty() {
                    app.settings
                        .assistant_address
                        .trim()
                        .trim_end_matches('/')
                        .to_owned()
                } else {
                    p.address.to_owned()
                },
                model: app.settings.assistant_model.trim().to_owned(),
            },
            None => Self::Claude,
        }
    }

    fn key_file(&self) -> &'static str {
        match self {
            Self::Claude => KEY_FILE,
            Self::Other { provider, .. } => {
                preset(provider).map_or("assistant-key-other", |p| p.key_file)
            }
        }
    }

    fn name(&self) -> String {
        match self {
            Self::Claude => "Claude".to_owned(),
            Self::Other {
                provider: "other", ..
            } => "the AI service".to_owned(),
            Self::Other { provider, .. } => preset(provider).map_or("", |p| p.name).to_owned(),
        }
    }

    fn company(&self) -> &'static str {
        match self {
            Self::Claude => "Anthropic",
            Self::Other { provider, .. } => preset(provider).map_or("", |p| p.company),
        }
    }

    fn custom(&self) -> bool {
        matches!(
            self,
            Self::Other {
                provider: "other",
                ..
            }
        )
    }

    fn local(&self) -> bool {
        match self {
            Self::Claude => false,
            Self::Other { address, .. } => {
                let rest = address.split("://").nth(1).unwrap_or(address);
                let host = if rest.starts_with('[') {
                    rest.split(']').next().map_or("", |h| h.trim_start_matches('['))
                } else {
                    rest.split(['/', ':']).next().unwrap_or("")
                };
                matches!(host, "localhost" | "127.0.0.1" | "::1")
            }
        }
    }
}

const SYSTEM: &str = "You are the Assistant inside Latch, a calm desktop webhook studio and relay by webhookstudios.

How to work:
- Call read_project first to inspect the active routes, signature verification settings, filters, transforms, destinations, secret names/env vars, and recent captured events.
- Never ask for or invent real production secret values; reference secret names and env_var placeholders (like LATCH_SIGNING_SECRET).
- When building routes, filters, JSON transforms (FieldMap or JsonTemplate with {{body.x}}, {{header.x}}, {{now}}, {{uuid}}), or loading test payloads, call propose_changes with plain-English explanations.
- Keep replies concise, warm, and in plain English without Markdown headings.";

#[derive(Clone)]
enum Entry {
    User(String),
    Reply(String),
    Proposal {
        summary: String,
        explanations: Vec<String>,
        state: ProposalState,
    },
    Note(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProposalState {
    Waiting,
    Applied,
    Rejected,
}

struct Approval {
    tool_use_id: String,
    input: Value,
    entry: usize,
    results: Vec<(String, Result<String, String>)>,
}

#[derive(Default)]
struct State {
    messages: Vec<Value>,
    log: Vec<Entry>,
    pending: Option<Receiver<Result<Value, String>>>,
    approval: Option<Approval>,
    draft: String,
    steps: usize,
    key_draft: String,
    service: Service,
    key: Option<String>,
    claude_model: String,
    models: Vec<String>,
    models_of: Option<Service>,
    models_pending: Option<Receiver<Result<Vec<String>, String>>>,
    conversation_usage: Usage,
    session_usage: Usage,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Usage {
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    cache_write_tokens: u64,
    estimated_usd: f64,
    requests: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct TurnUsage {
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    cache_write_tokens: u64,
    reported_usd: Option<f64>,
}

impl Usage {
    fn record(&mut self, service: &Service, model: &str, turn: TurnUsage) {
        self.input_tokens = self.input_tokens.saturating_add(turn.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(turn.output_tokens);
        self.cache_read_tokens = self.cache_read_tokens.saturating_add(turn.cache_read_tokens);
        self.cache_write_tokens = self.cache_write_tokens.saturating_add(turn.cache_write_tokens);
        self.requests = self.requests.saturating_add(1);
        if let Some(usd) = estimate_cost(service, model, &turn) {
            self.estimated_usd += usd;
        }
    }

    fn total_tokens(self) -> u64 {
        self.input_tokens
            .saturating_add(self.output_tokens)
            .saturating_add(self.cache_read_tokens)
            .saturating_add(self.cache_write_tokens)
    }
}

fn estimate_cost(service: &Service, model: &str, u: &TurnUsage) -> Option<f64> {
    if let Some(reported) = u.reported_usd {
        return Some(reported);
    }
    if service.local() {
        return Some(0.0);
    }
    let m = model.to_ascii_lowercase();
    let rates: (f64, f64, f64, f64) = match service {
        Service::Claude => {
            if m.contains("opus") {
                (15.0, 75.0, 1.5, 18.75)
            } else if m.contains("haiku") {
                (0.8, 4.0, 0.08, 1.0)
            } else {
                (3.0, 15.0, 0.3, 3.75)
            }
        }
        Service::Other {
            provider: "openai", ..
        } => {
            if m.contains("mini") || m.contains("nano") {
                (0.15, 0.6, 0.075, 0.0)
            } else {
                (2.5, 10.0, 1.25, 0.0)
            }
        }
        Service::Other {
            provider: "gemini", ..
        } => {
            if m.contains("pro") {
                (1.25, 5.0, 0.3125, 0.0)
            } else {
                (0.15, 0.6, 0.0375, 0.0)
            }
        }
        Service::Other {
            provider: "kimi", ..
        } => (0.6, 2.5, 0.15, 0.0),
        Service::Other { .. } => return None,
    };
    Some(
        (u.input_tokens as f64 * rates.0
            + u.output_tokens as f64 * rates.1
            + u.cache_read_tokens as f64 * rates.2
            + u.cache_write_tokens as f64 * rates.3)
            / 1_000_000.0,
    )
}

fn format_usd(usd: f64) -> String {
    if usd < 0.000_05 {
        "$0.00".to_owned()
    } else if usd < 0.01 {
        format!("${usd:.4}")
    } else {
        format!("${usd:.2}")
    }
}

fn format_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn shared(ctx: &egui::Context) -> Arc<Mutex<State>> {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_insert_with(egui::Id::unique("latch.assistant"), || {
            Arc::new(Mutex::new(State::default()))
        })
        .clone()
    })
}

fn settings_dir(app: &LatchApp) -> Option<PathBuf> {
    app.paths.config.parent().map(Path::to_path_buf)
}

fn read_key(app: &LatchApp, service: &Service) -> Option<String> {
    if *service == Service::Claude
        && let Some(k) = std::env::var("ANTHROPIC_API_KEY")
            .ok()
            .filter(|k| !k.trim().is_empty())
    {
        return Some(k.trim().to_owned());
    }
    if let Service::Other {
        provider: "openai", ..
    } = service
        && let Some(k) = std::env::var("OPENAI_API_KEY")
            .ok()
            .filter(|k| !k.trim().is_empty())
    {
        return Some(k.trim().to_owned());
    }
    if let Service::Other {
        provider: "gemini", ..
    } = service
        && let Some(k) = std::env::var("GEMINI_API_KEY")
            .ok()
            .filter(|k| !k.trim().is_empty())
    {
        return Some(k.trim().to_owned());
    }
    let dir = settings_dir(app)?;
    std::fs::read_to_string(dir.join(service.key_file()))
        .ok()
        .map(|k| k.trim().to_owned())
        .filter(|k| !k.is_empty())
}

fn save_key(app: &LatchApp, service: &Service, secret: &str) -> Result<(), String> {
    let dir =
        settings_dir(app).ok_or_else(|| "No settings folder available.".to_owned())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(service.key_file());
    #[cfg(unix)]
    {
        use std::io::Write as _;
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| e.to_string())?;
        f.set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|e| e.to_string())?;
        f.write_all(secret.trim().as_bytes())
            .map_err(|e| e.to_string())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&path, secret.trim()).map_err(|e| e.to_string())
    }
}

fn forget_key(app: &LatchApp, service: &Service) {
    if let Some(dir) = settings_dir(app) {
        let _ = std::fs::remove_file(dir.join(service.key_file()));
    }
}

fn ready(app: &LatchApp) -> bool {
    match Service::of(app) {
        Service::Claude => read_key(app, &Service::Claude).is_some(),
        Service::Other { address, model, .. } => {
            if address.is_empty() || model.is_empty() {
                return false;
            }
            let svc = Service::of(app);
            svc.local() || read_key(app, &svc).is_some()
        }
    }
}

fn http_agent(service: &Service, timeout: Duration) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(!service.local())
        .max_redirects(0)
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .user_agent("Latch")
        .build()
        .into()
}

fn request_chat(service: &Service, api_key: Option<&str>, body: &Value) -> Result<Value, String> {
    let agent = http_agent(service, Duration::from_secs(180));
    let name = service.name();
    let sent = match service {
        Service::Claude => agent
            .post("https://api.anthropic.com/v1/messages")
            .header("x-api-key", api_key.unwrap_or_default())
            .header("anthropic-version", "2023-06-01")
            .header("content-type", "application/json")
            .send(body.to_string()),
        Service::Other { address, .. } => {
            let mut req = agent
                .post(format!("{address}/chat/completions"))
                .header("content-type", "application/json");
            if let Some(k) = api_key {
                req = req.header("authorization", format!("Bearer {k}"));
            }
            req.send(body.to_string())
        }
    };
    let mut response = sent.map_err(|e| format!("Couldn't reach {name}: {e}"))?;
    let status = response.status().as_u16();
    let text = response
        .body_mut()
        .with_config()
        .limit(16 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| e.to_string())?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|_| format!("{name} sent a response Latch couldn't read (status {status})."))?;
    match status {
        200 => Ok(value),
        401 | 403 => Err("The API key wasn't accepted. Check or replace it below.".to_owned()),
        404 => Err("The service didn't recognize the address or model name.".to_owned()),
        429 => Err("Too many requests right now. Wait a moment and try again.".to_owned()),
        500..=599 => Err(format!("{name} is busy or unavailable. Try again in a moment.")),
        _ => Err(value["error"]["message"]
            .as_str()
            .map_or_else(|| format!("The request failed (status {status})"), str::to_owned)),
    }
}

fn fetch_models(service: &Service, api_key: Option<&str>) -> Result<Vec<String>, String> {
    let Service::Other { address, .. } = service else {
        return Ok(vec![DEFAULT_CLAUDE_MODEL.to_owned()]);
    };
    let mut req = http_agent(service, Duration::from_secs(30)).get(format!("{address}/models"));
    if let Some(k) = api_key {
        req = req.header("authorization", format!("Bearer {k}"));
    }
    let mut resp = req
        .call()
        .map_err(|e| format!("Couldn't reach {}: {e}", service.name()))?;
    let status = resp.status().as_u16();
    let text = resp
        .body_mut()
        .with_config()
        .limit(8 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| e.to_string())?;
    if status != 200 {
        return Err(format!("The service didn't list models (status {status})."));
    }
    let value: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut ids: Vec<String> = value["data"]
        .as_array()
        .or_else(|| value["models"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|m| m["id"].as_str().or_else(|| m["name"].as_str()))
        .map(|id| id.trim_start_matches("models/").to_owned())
        .collect();
    ids.sort();
    ids.dedup();
    Ok(ids)
}

fn send(st: &mut State) {
    st.steps += 1;
    let service = st.service.clone();
    let api_key = st.key.clone();
    let tools = assistant_tools::tools_schema();
    let body = match &service {
        Service::Claude => json!({
            "model": if st.claude_model.is_empty() { DEFAULT_CLAUDE_MODEL } else { st.claude_model.as_str() },
            "max_tokens": 8192,
            "system": SYSTEM,
            "tools": tools,
            "messages": st.messages,
        }),
        Service::Other { model, .. } => {
            let functions: Vec<Value> = tools
                .as_array()
                .into_iter()
                .flatten()
                .map(|t| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": t["name"],
                            "description": t["description"],
                            "parameters": t["input_schema"]
                        }
                    })
                })
                .collect();
            let mut messages = vec![json!({"role": "system", "content": SYSTEM})];
            messages.extend(st.messages.iter().cloned());
            json!({ "model": model, "messages": messages, "tools": functions })
        }
    };
    let (tx, rx) = channel();
    st.pending = Some(rx);
    std::thread::spawn(move || {
        let _ = tx.send(request_chat(&service, api_key.as_deref(), &body));
    });
}

struct Turn {
    message: Value,
    texts: Vec<String>,
    calls: Vec<(String, String, Result<Value, String>)>,
    usage: Option<TurnUsage>,
}

fn read_turn(service: &Service, response: &Value) -> Turn {
    let usage = response.get("usage").filter(|u| u.is_object()).map(|u| {
        let g = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
        let reported_usd = u
            .get("cost")
            .or_else(|| u.get("total_cost"))
            .and_then(Value::as_f64);
        match service {
            Service::Claude => TurnUsage {
                input_tokens: g("input_tokens"),
                output_tokens: g("output_tokens"),
                cache_read_tokens: g("cache_read_input_tokens"),
                cache_write_tokens: g("cache_creation_input_tokens"),
                reported_usd,
            },
            Service::Other { .. } => TurnUsage {
                input_tokens: u
                    .get("prompt_tokens")
                    .or_else(|| u.get("input_tokens"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                output_tokens: u
                    .get("completion_tokens")
                    .or_else(|| u.get("output_tokens"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                reported_usd,
            },
        }
    });

    match service {
        Service::Claude => {
            let content = response["content"].clone();
            let blocks = content.as_array().cloned().unwrap_or_default();
            let texts = blocks
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str().map(str::to_owned))
                .collect();
            let calls = blocks
                .iter()
                .filter(|b| b["type"] == "tool_use")
                .map(|b| {
                    (
                        b["id"].as_str().unwrap_or_default().to_owned(),
                        b["name"].as_str().unwrap_or_default().to_owned(),
                        Ok(b["input"].clone()),
                    )
                })
                .collect();
            Turn {
                message: json!({ "role": "assistant", "content": content }),
                texts,
                calls,
                usage,
            }
        }
        Service::Other { .. } => {
            let choice = &response["choices"][0];
            let mut message = choice["message"].clone();
            if !message.is_object() {
                message = json!({ "role": "assistant", "content": "" });
            }
            message["role"] = json!("assistant");
            let texts = message["content"]
                .as_str()
                .map(str::to_owned)
                .into_iter()
                .collect();
            let calls = message["tool_calls"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| {
                    let id = c["id"].as_str().unwrap_or_default().to_owned();
                    let name = c["function"]["name"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned();
                    let input = match &c["function"]["arguments"] {
                        Value::String(s) => {
                            serde_json::from_str(s).map_err(|e| format!("Invalid tool JSON: {e}"))
                        }
                        other => Ok(other.clone()),
                    };
                    (id, name, input)
                })
                .collect();
            Turn {
                message,
                texts,
                calls,
                usage,
            }
        }
    }
}

fn answer_tools(st: &mut State, results: Vec<(String, Result<String, String>)>) {
    match st.service {
        Service::Claude => {
            let blocks: Vec<Value> = results
                .into_iter()
                .map(|(id, r)| match r {
                    Ok(content) => {
                        json!({ "type": "tool_result", "tool_use_id": id, "content": content })
                    }
                    Err(e) => {
                        json!({ "type": "tool_result", "tool_use_id": id, "is_error": true, "content": e })
                    }
                })
                .collect();
            st.messages.push(json!({ "role": "user", "content": blocks }));
        }
        Service::Other { .. } => {
            for (id, r) in results {
                let content = r.unwrap_or_else(|e| format!("Error: {e}"));
                st.messages
                    .push(json!({ "role": "tool", "tool_call_id": id, "content": content }));
            }
        }
    }
    if st.steps >= MAX_STEPS {
        st.log.push(Entry::Note(
            "Stopped after several steps. Ask again to continue.".to_owned(),
        ));
        return;
    }
    send(st);
}

fn ask(app: &LatchApp, ctx: &egui::Context, text: String) {
    if !ready(app) {
        return;
    }
    let service = Service::of(app);
    let shared = shared(ctx);
    let Ok(mut st) = shared.lock() else {
        return;
    };
    if st.pending.is_some() || st.approval.is_some() {
        return;
    }
    if st.service != service {
        st.messages.clear();
        st.conversation_usage = Usage::default();
        st.service = service.clone();
    }
    st.key = read_key(app, &service);
    st.claude_model = claude_model(app).to_owned();
    st.log.push(Entry::User(text.clone()));
    st.messages.push(json!({ "role": "user", "content": text }));
    st.steps = 0;
    send(&mut st);
    ctx.request_repaint();
}

/// Polls active background AI chat requests between frames.
pub fn tick(app: &mut LatchApp, ctx: &egui::Context) {
    let shared = shared(ctx);
    let Ok(mut st) = shared.lock() else {
        return;
    };
    let Some(rx) = st.pending.as_ref() else {
        return;
    };
    let answer = match rx.try_recv() {
        Ok(a) => a,
        Err(TryRecvError::Empty) => {
            ctx.request_repaint_after(Duration::from_millis(120));
            return;
        }
        Err(TryRecvError::Disconnected) => Err("The request stopped unexpectedly.".to_owned()),
    };
    st.pending = None;
    ctx.request_repaint();

    let response = match answer {
        Ok(r) => r,
        Err(e) => {
            st.log.push(Entry::Note(e));
            if st
                .messages
                .last()
                .is_some_and(|m| m["role"] == "user" && m["content"].is_string())
            {
                st.messages.pop();
            }
            return;
        }
    };

    let turn = read_turn(&st.service, &response);
    if let Some(usage) = turn.usage {
        let model = match &st.service {
            Service::Claude => st.claude_model.clone(),
            Service::Other { model, .. } => model.clone(),
        };
        let svc = st.service.clone();
        st.conversation_usage.record(&svc, &model, usage);
        st.session_usage.record(&svc, &model, usage);
    }
    st.messages.push(turn.message);
    for reply in turn.texts.iter().filter(|t| !t.trim().is_empty()) {
        st.log.push(Entry::Reply(reply.clone()));
    }
    if turn.calls.is_empty() {
        return;
    }

    let mut results = Vec::new();
    let mut proposal: Option<(String, Value)> = None;

    for (id, name, input_res) in turn.calls {
        let input = match input_res {
            Ok(v) => v,
            Err(e) => {
                results.push((id, Err(e)));
                continue;
            }
        };
        match name.as_str() {
            "read_project" => {
                results.push((id, Ok(assistant_tools::read_project(app).to_string())));
            }
            "propose_changes" => {
                proposal = Some((id, input));
            }
            other => {
                results.push((id, Err(format!("Unknown tool '{other}'"))));
            }
        }
    }

    if let Some((tid, input)) = proposal {
        let summary = input
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or("Proposed webhook changes")
            .to_owned();
        let explanations: Vec<String> = input
            .get("changes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|c| c.get("explanation").and_then(Value::as_str).map(str::to_owned))
            .collect();
        if app.settings.assistant_auto {
            let applied = assistant_tools::apply_proposal(app, &input);
            st.log.push(Entry::Proposal {
                summary,
                explanations,
                state: ProposalState::Applied,
            });
            results.push((tid, Ok(applied.to_string())));
            answer_tools(&mut st, results);
        } else {
            let entry = st.log.len();
            st.log.push(Entry::Proposal {
                summary,
                explanations,
                state: ProposalState::Waiting,
            });
            st.approval = Some(Approval {
                tool_use_id: tid,
                input,
                entry,
                results,
            });
        }
        return;
    }

    answer_tools(&mut st, results);
}

fn decide(app: &mut LatchApp, st: &mut State, apply: bool) {
    let Some(a) = st.approval.take() else { return };
    let text = if apply {
        assistant_tools::apply_proposal(app, &a.input).to_string()
    } else {
        "The user rejected these changes; nothing was changed.".to_owned()
    };
    if let Some(Entry::Proposal { state, .. }) = st.log.get_mut(a.entry) {
        *state = if apply {
            ProposalState::Applied
        } else {
            ProposalState::Rejected
        };
    }
    let mut results = a.results;
    results.push((a.tool_use_id, Ok(text)));
    answer_tools(st, results);
}

fn service_byline(app: &LatchApp, service: &Service) -> String {
    match service {
        Service::Claude => {
            let id = claude_model(app);
            let label = CLAUDE_MODELS
                .iter()
                .find(|(i, _)| *i == id)
                .map_or(id, |(_, n)| *n);
            format!("Using {label}")
        }
        Service::Other {
            model, provider, ..
        } if !model.is_empty() => {
            let label = preset(provider)
                .and_then(|p| p.models.iter().find(|(i, _)| i == model))
                .map_or(model.as_str(), |(_, n)| *n);
            format!("Using {label}")
        }
        s if s.custom() => "Another AI service".to_owned(),
        s => format!("Works with {}", s.name()),
    }
}

/// Renders the Sedge AI Assistant pane inside the right sidebar.
pub fn show_assistant_pane(ui: &mut Ui, app: &mut LatchApp) {
    let ctx = ui.ctx().clone();
    let p = kit::palette(&ctx);
    let service = Service::of(app);
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);

    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("{} Assistant", icons::SPARKLE))
                .strong()
                .color(p.accent),
        );
        ui.label(
            RichText::new(format!("· {}", service_byline(app, &service)))
                .small()
                .color(p.muted),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if kit::icon_button_sized(ui, icons::X, "Close Assistant", 14.0, true, None).clicked() {
                app.show_assistant = false;
            }
        });
    });
    ui.add_space(6.0);

    let shared = shared(&ctx);
    let open_key = ui.make_persistent_id("latch.assistant.settings_open");
    let mut show_settings = ui.data(|d| d.get_temp::<bool>(open_key)).unwrap_or(false);

    if !ready(app) {
        ScrollArea::vertical().show(ui, |ui| {
            kit::section_card(ui, "Connect an AI service", |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Build webhook routes, write JSON transforms, or debug failed deliveries with your own API key or a free local model (Ollama).",
                        )
                        .small()
                        .color(p.muted),
                    )
                    .wrap(),
                );
                ui.add_space(6.0);
                if let Ok(mut st) = shared.lock() {
                    draw_settings(app, ui, &p, &mut st);
                }
            });
        });
        return;
    }

    if ui
        .checkbox(&mut app.settings.assistant_auto, "Apply changes without asking")
        .changed()
    {
        app.settings.save(&app.paths.config);
    }
    ui.add_space(4.0);

    let mut prompt_to_send: Option<String> = None;
    ScrollArea::vertical().show(ui, |ui| {
        if let Ok(mut st) = shared.lock() {
            if st.log.is_empty() {
                ui.label(RichText::new("Try asking:").small().color(p.muted));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::splat(4.0);
                    for (label, prompt) in [
                        (
                            "Build a route",
                            "Read my project and create a new webhook route that verifies Standard Webhooks signatures and forwards to http://127.0.0.1:3000/webhooks.",
                        ),
                        (
                            "Write a transform",
                            "Inspect the selected route's sample payload and build a clean Field map transform extracting the key fields.",
                        ),
                        (
                            "Debug last failure",
                            "Read my recent events and explain why the latest failed or rejected webhook happened, and propose a fix.",
                        ),
                        (
                            "Harden security",
                            "Review all routes for missing signature checks, replay windows, or idempotency headers and propose improvements.",
                        ),
                    ] {
                        if kit::pill_small(ui, false, label).clicked() {
                            prompt_to_send = Some(prompt.to_owned());
                        }
                    }
                });
                ui.add_space(6.0);
            }

            let mut decision = None;
            for entry in &st.log {
                ui.add_space(5.0);
                match entry {
                    Entry::User(text) => {
                        egui::Frame::new()
                            .fill(kit::mix(p.card_bg, p.accent_bg, 0.18))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(9, 6))
                            .show(ui, |ui| {
                                ui.label(RichText::new(text).size(12.5));
                            });
                    }
                    Entry::Reply(text) => {
                        ui.label(RichText::new(text).size(12.5));
                    }
                    Entry::Note(text) => {
                        ui.label(RichText::new(text).small().italics().color(p.muted));
                    }
                    Entry::Proposal {
                        summary,
                        explanations,
                        state,
                    } => {
                        let border = if *state == ProposalState::Waiting {
                            p.accent
                        } else {
                            p.line
                        };
                        egui::Frame::new()
                            .fill(p.window_bg)
                            .stroke(Stroke::new(1.0, border))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(9, 8))
                            .show(ui, |ui| {
                                ui.label(RichText::new("Proposed changes").small().color(p.muted));
                                ui.label(RichText::new(summary).strong().size(12.5));
                                for (i, e) in explanations.iter().enumerate() {
                                    ui.label(RichText::new(format!("{}. {e}", i + 1)).size(12.0));
                                }
                                ui.add_space(6.0);
                                match state {
                                    ProposalState::Waiting => {
                                        ui.horizontal(|ui| {
                                            if kit::suggested_button(ui, "Apply").clicked() {
                                                decision = Some(true);
                                            }
                                            if ui.button("Reject").clicked() {
                                                decision = Some(false);
                                            }
                                        });
                                    }
                                    ProposalState::Applied => {
                                        ui.label(
                                            RichText::new("Applied to project.")
                                                .small()
                                                .color(p.muted),
                                        );
                                    }
                                    ProposalState::Rejected => {
                                        ui.label(
                                            RichText::new("Rejected.").small().color(p.muted),
                                        );
                                    }
                                }
                            });
                    }
                }
            }
            if let Some(yes) = decision {
                decide(app, &mut st, yes);
            }

            let busy = st.pending.is_some();
            if busy {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                    ui.label(RichText::new("Working…").small().color(p.muted));
                });
            }

            ui.add_space(8.0);
            let can_type = !busy && st.approval.is_none();
            ui.add_enabled_ui(can_type, |ui| {
                let cw = ui.available_width().max(160.0);
                ui.add(
                    egui::TextEdit::multiline(&mut st.draft)
                        .hint_text("Ask to create a route, transform JSON, or debug…")
                        .desired_rows(3)
                        .desired_width(cw),
                );
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                let can_send = can_type && !st.draft.trim().is_empty();
                if ui
                    .add_enabled_ui(can_send, |ui| kit::suggested_button(ui, "Send"))
                    .inner
                    .clicked()
                {
                    prompt_to_send = Some(st.draft.trim().to_owned());
                    st.draft.clear();
                }
                if busy && ui.button("Stop").clicked() {
                    st.pending = None;
                    st.log.push(Entry::Note("Stopped.".to_owned()));
                }
                if !busy && !st.log.is_empty() && ui.button("New chat").clicked() {
                    let sess = st.session_usage;
                    *st = State {
                        session_usage: sess,
                        ..State::default()
                    };
                }
            });

            if st.session_usage.requests > 0 {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!(
                        "Chat: {} tok ({}) · Session: {}",
                        format_tokens(st.conversation_usage.total_tokens()),
                        format_usd(st.conversation_usage.estimated_usd),
                        format_usd(st.session_usage.estimated_usd),
                    ))
                    .small()
                    .color(p.muted),
                );
            }
        }

        if let Some(q) = prompt_to_send {
            ask(app, &ctx, q);
        }

        ui.add_space(10.0);
        let chev = if show_settings {
            icons::CARET_DOWN
        } else {
            icons::CARET_RIGHT
        };
        if ui.button(format!("{chev} AI service & key")).clicked() {
            show_settings = !show_settings;
            ui.data_mut(|d| d.insert_temp(open_key, show_settings));
        }
        if show_settings
            && let Ok(mut st) = shared.lock()
        {
            ui.add_space(6.0);
            kit::section_card(ui, "", |ui| {
                draw_settings(app, ui, &p, &mut st);
            });
        }
    });
}

fn draw_settings(app: &mut LatchApp, ui: &mut Ui, p: &kit::Palette, st: &mut State) {
    let names: Vec<(&str, &str)> = std::iter::once(("claude", "Claude"))
        .chain(PRESETS.iter().map(|pr| (pr.id, pr.name)))
        .collect();
    let current = if preset(&app.settings.assistant_provider).is_some() {
        app.settings.assistant_provider.as_str()
    } else {
        "claude"
    };
    let shown = names
        .iter()
        .find(|(id, _)| *id == current)
        .map_or("Claude", |(_, n)| *n);

    let field_w = ui.available_width().clamp(140.0, 260.0);
    ui.label(RichText::new("AI service").small().color(p.muted));
    let mut picked: Option<&'static str> = None;
    egui::ComboBox::from_id_salt("latch.assistant.service")
        .selected_text(shown)
        .width(field_w)
        .show_ui(ui, |ui| {
            for (id, name) in &names {
                if ui.selectable_label(*id == current, *name).clicked() {
                    picked = Some(id);
                }
            }
        });
    if let Some(id) = picked
        && id != current
    {
        app.settings.assistant_model = preset(id)
            .map_or_else(|| DEFAULT_CLAUDE_MODEL.to_owned(), |pr| pr.model.to_owned());
        app.settings.assistant_provider = if id == "claude" {
            String::new()
        } else {
            id.to_owned()
        };
        app.settings.save(&app.paths.config);
    }

    let service = Service::of(app);
    ui.add_space(6.0);

    if service.custom() {
        ui.label(
            RichText::new("Server address (OpenAI-compatible /v1)")
                .small()
                .color(p.muted),
        );
        if ui
            .add(
                egui::TextEdit::singleline(&mut app.settings.assistant_address)
                    .hint_text("http://localhost:11434/v1")
                    .desired_width(ui.available_width()),
            )
            .changed()
        {
            app.settings.save(&app.paths.config);
        }
        if ui.small_button("Use local Ollama (free)").clicked() {
            app.settings.assistant_address = LOCAL_ADDRESS.to_owned();
            if app.settings.assistant_model.is_empty() {
                app.settings.assistant_model = "llama3.2".to_owned();
            }
            app.settings.save(&app.paths.config);
        }
        ui.add_space(4.0);
    }

    ui.label(RichText::new("Model").small().color(p.muted));
    let mut known: Vec<(String, String)> = match &service {
        Service::Claude => CLAUDE_MODELS
            .iter()
            .map(|(i, n)| ((*i).to_owned(), (*n).to_owned()))
            .collect(),
        Service::Other { provider, .. } => preset(provider)
            .map(|pr| {
                pr.models
                    .iter()
                    .map(|(i, n)| ((*i).to_owned(), (*n).to_owned()))
                    .collect()
            })
            .unwrap_or_default(),
    };
    if st
        .models_of
        .as_ref()
        .is_some_and(|s| s.key_file() == service.key_file())
    {
        for m in &st.models {
            if !known.iter().any(|(i, _)| i == m) {
                known.push((m.clone(), m.clone()));
            }
        }
    }
    let cur_model = if service == Service::Claude {
        claude_model(app).to_owned()
    } else {
        app.settings.assistant_model.trim().to_owned()
    };
    if !known.is_empty() {
        let mlabel = known
            .iter()
            .find(|(i, _)| *i == cur_model)
            .map(|(_, n)| n.as_str())
            .unwrap_or(&cur_model);
        egui::ComboBox::from_id_salt("latch.assistant.model")
            .selected_text(if mlabel.is_empty() {
                "Select model"
            } else {
                mlabel
            })
            .width(field_w)
            .show_ui(ui, |ui| {
                for (id, label) in &known {
                    if ui.selectable_label(*id == cur_model, label).clicked() {
                        app.settings.assistant_model = id.clone();
                        app.settings.save(&app.paths.config);
                    }
                }
            });
    }
    if service.custom()
        && ui
            .add(
                egui::TextEdit::singleline(&mut app.settings.assistant_model)
                    .hint_text("Model ID (e.g. llama3.2, qwen2.5)")
                    .desired_width(ui.available_width()),
            )
            .changed()
    {
        app.settings.save(&app.paths.config);
    }

    if let Service::Other { address, .. } = &service
        && !address.is_empty()
    {
        if let Some(rx) = &st.models_pending
            && let Ok(res) = rx.try_recv()
        {
            st.models_pending = None;
            match res {
                Ok(list) => {
                    st.models = list;
                    st.models_of = Some(service.clone());
                }
                Err(e) => st.log.push(Entry::Note(e)),
            }
        }
        if ui.small_button("Fetch available models").clicked() && st.models_pending.is_none() {
            let svc = service.clone();
            let k = read_key(app, &service);
            let (tx, rx) = channel();
            st.models_pending = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(fetch_models(&svc, k.as_deref()));
            });
        }
    }

    ui.add_space(6.0);
    if !service.local() {
        let has_key = read_key(app, &service).is_some();
        ui.label(
            RichText::new("API key (stored owner-only)")
                .small()
                .color(p.muted),
        );
        if has_key {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Key saved").small().color(p.accent));
                if ui.small_button("Remove key").clicked() {
                    forget_key(app, &service);
                }
            });
        } else {
            ui.add(
                egui::TextEdit::singleline(&mut st.key_draft)
                    .password(true)
                    .hint_text("Paste API key…")
                    .desired_width(field_w),
            );
            if ui
                .add_enabled(
                    !st.key_draft.trim().is_empty(),
                    egui::Button::new("Save key"),
                )
                .clicked()
            {
                match save_key(app, &service, &st.key_draft) {
                    Ok(()) => {
                        st.key_draft.clear();
                        app.toast("Saved API key");
                    }
                    Err(e) => app.toast(e),
                }
            }
        }
    } else {
        ui.add(
            egui::Label::new(
                RichText::new("Runs locally on your computer — nothing leaves this PC.")
                    .small()
                    .color(p.muted),
            )
            .wrap(),
        );
    }

    if !service.local() && !service.company().is_empty() {
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new(format!(
                    "Only sent to {} when you click Send. Keys stay in your config folder.",
                    service.company()
                ))
                .small()
                .color(p.muted),
            )
            .wrap(),
        );
    }
}
