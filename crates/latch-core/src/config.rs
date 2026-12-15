//! Declarative `relay.toml` configuration model for Latch projects and routes.

use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RelayProject {
    pub name: String,
    pub description: String,
    pub listen_host: String,
    pub listen_port: u16,
    pub secrets: Vec<SecretDef>,
    pub routes: Vec<Route>,
}

impl Default for RelayProject {
    fn default() -> Self {
        Self {
            name: "Untitled relay".to_string(),
            description: "Local webhook pipeline".to_string(),
            listen_host: "127.0.0.1".to_string(),
            listen_port: 8787,
            secrets: vec![SecretDef {
                name: "signing_secret".to_string(),
                env_var: "LATCH_SIGNING_SECRET".to_string(),
                local_value: "whsec_bGF0Y2gtZGV2LXNlY3JldC1rZXktMzItYnl0ZXM=".to_string(),
            }],
            routes: vec![Route::default()],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SecretDef {
    pub name: String,
    pub env_var: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub local_value: String,
}

impl Default for SecretDef {
    fn default() -> Self {
        Self {
            name: "signing_secret".to_string(),
            env_var: "LATCH_SIGNING_SECRET".to_string(),
            local_value: String::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum SignatureScheme {
    #[default]
    None,
    HmacSha256Hex,
    TimestampedHmac,
    StandardWebhooks,
    BearerToken,
}

impl SignatureScheme {
    pub const ALL: &[Self] = &[
        Self::None,
        Self::HmacSha256Hex,
        Self::TimestampedHmac,
        Self::StandardWebhooks,
        Self::BearerToken,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "No signature check",
            Self::HmacSha256Hex => "HMAC-SHA256 hex header",
            Self::TimestampedHmac => "Timestamped HMAC (t=...,v1=...)",
            Self::StandardWebhooks => "Standard Webhooks",
            Self::BearerToken => "Bearer token header",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::HmacSha256Hex => "HMAC hex",
            Self::TimestampedHmac => "Timestamped HMAC",
            Self::StandardWebhooks => "Standard Webhooks",
            Self::BearerToken => "Bearer token",
        }
    }

    pub fn default_header(self) -> &'static str {
        match self {
            Self::None => "",
            Self::HmacSha256Hex => "x-hub-signature-256",
            Self::TimestampedHmac => "x-webhook-signature",
            Self::StandardWebhooks => "webhook-signature",
            Self::BearerToken => "authorization",
        }
    }

    pub fn default_prefix(self) -> &'static str {
        match self {
            Self::None => "",
            Self::HmacSha256Hex => "sha256=",
            Self::TimestampedHmac => "",
            Self::StandardWebhooks => "",
            Self::BearerToken => "Bearer ",
        }
    }

    pub fn uses_timestamp(self) -> bool {
        matches!(self, Self::TimestampedHmac | Self::StandardWebhooks)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VerifyConfig {
    pub scheme: SignatureScheme,
    pub header: String,
    pub prefix: String,
    pub secret_name: String,
    pub tolerance_secs: u64,
    pub idempotency_header: String,
}

impl Default for VerifyConfig {
    fn default() -> Self {
        Self {
            scheme: SignatureScheme::None,
            header: "x-hub-signature-256".to_string(),
            prefix: "sha256=".to_string(),
            secret_name: "signing_secret".to_string(),
            tolerance_secs: 300,
            idempotency_header: "webhook-id".to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum FilterMode {
    #[default]
    All,
    Any,
}

impl FilterMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "Match all rules",
            Self::Any => "Match any rule",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum FilterOp {
    #[default]
    Equals,
    NotEquals,
    Contains,
    Exists,
    GreaterThan,
    LessThan,
}

impl FilterOp {
    pub const ALL: &[Self] = &[
        Self::Equals,
        Self::NotEquals,
        Self::Contains,
        Self::Exists,
        Self::GreaterThan,
        Self::LessThan,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Equals => "equals",
            Self::NotEquals => "does not equal",
            Self::Contains => "contains",
            Self::Exists => "exists",
            Self::GreaterThan => "greater than",
            Self::LessThan => "less than",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FilterRule {
    pub path: String,
    pub op: FilterOp,
    pub value: String,
}

impl Default for FilterRule {
    fn default() -> Self {
        Self {
            path: "event".to_string(),
            op: FilterOp::Equals,
            value: "order.paid".to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct FilterConfig {
    pub enabled: bool,
    pub mode: FilterMode,
    pub rules: Vec<FilterRule>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum TransformMode {
    #[default]
    PassThrough,
    FieldMap,
    JsonTemplate,
}

impl TransformMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::PassThrough => "Pass through",
            Self::FieldMap => "Field map",
            Self::JsonTemplate => "JSON template",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FieldMapping {
    pub key: String,
    pub template: String,
}

impl Default for FieldMapping {
    fn default() -> Self {
        Self {
            key: "event_type".to_string(),
            template: "{{body.event}}".to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TransformConfig {
    pub mode: TransformMode,
    pub mappings: Vec<FieldMapping>,
    pub template_json: String,
}

impl Default for TransformConfig {
    fn default() -> Self {
        Self {
            mode: TransformMode::PassThrough,
            mappings: vec![
                FieldMapping {
                    key: "event".to_string(),
                    template: "{{body.event}}".to_string(),
                },
                FieldMapping {
                    key: "received_at".to_string(),
                    template: "{{now}}".to_string(),
                },
            ],
            template_json: "{\n  \"event\": \"{{body.event}}\",\n  \"received_at\": \"{{now}}\"\n}"
                .to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct HeaderPair {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutboundSignConfig {
    pub enabled: bool,
    pub scheme: SignatureScheme,
    pub header: String,
    pub prefix: String,
    pub secret_name: String,
}

impl Default for OutboundSignConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            scheme: SignatureScheme::StandardWebhooks,
            header: "webhook-signature".to_string(),
            prefix: String::new(),
            secret_name: "signing_secret".to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RetryPolicy {
    pub max_attempts: u32,
    pub initial_backoff_ms: u64,
    pub max_backoff_ms: u64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            initial_backoff_ms: 500,
            max_backoff_ms: 10_000,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Destination {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub url: String,
    pub method: String,
    pub headers: Vec<HeaderPair>,
    pub timeout_ms: u64,
    pub outbound_sign: OutboundSignConfig,
    pub retry: RetryPolicy,
}

impl Default for Destination {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "Local handler".to_string(),
            enabled: true,
            url: "http://127.0.0.1:3000/webhooks".to_string(),
            method: "POST".to_string(),
            headers: Vec::new(),
            timeout_ms: 5_000,
            outbound_sign: OutboundSignConfig::default(),
            retry: RetryPolicy::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Route {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub path: String,
    pub methods: Vec<String>,
    pub sample_payload: String,
    pub verify: VerifyConfig,
    pub filter: FilterConfig,
    pub transform: TransformConfig,
    pub destinations: Vec<Destination>,
}

impl Default for Route {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "Order events".to_string(),
            enabled: true,
            path: "/hooks/orders".to_string(),
            methods: vec!["POST".to_string()],
            sample_payload: serde_json::to_string_pretty(&serde_json::json!({
                "id": "evt_1042",
                "event": "order.paid",
                "amount_cents": 4900,
                "currency": "USD",
                "customer": {
                    "id": "cus_881",
                    "email": "alex@example.org"
                }
            }))
            .unwrap_or_else(|_| "{}".to_string()),
            verify: VerifyConfig::default(),
            filter: FilterConfig::default(),
            transform: TransformConfig::default(),
            destinations: Vec::new(),
        }
    }
}

impl RelayProject {
    pub fn load_toml(path: &Path) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path)
            .map_err(|e| format!("Could not read {}: {e}", path.display()))?;
        let mut proj: Self = toml::from_str(&raw)
            .map_err(|e| format!("Could not parse {}: {e}", path.display()))?;
        proj.normalize_paths();
        Ok(proj)
    }

    pub fn save_toml(&self, path: &Path) -> Result<(), String> {
        let mut copy = self.clone();
        copy.normalize_paths();
        let text = toml::to_string_pretty(&copy)
            .map_err(|e| format!("Could not serialize project: {e}"))?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Could not create folder {}: {e}", parent.display()))?;
        }
        std::fs::write(path, text)
            .map_err(|e| format!("Could not write {}: {e}", path.display()))
    }

    /// Exports a portable `relay.toml` with local dev secret values stripped so it is safe to commit.
    pub fn to_portable_toml(&self) -> Result<String, String> {
        let mut portable = self.clone();
        portable.normalize_paths();
        for s in &mut portable.secrets {
            s.local_value.clear();
        }
        let body = toml::to_string_pretty(&portable)
            .map_err(|e| format!("Could not format relay config: {e}"))?;
        Ok(format!(
            "# Latch relay configuration — safe to commit (secrets read from environment variables)\n\n{body}"
        ))
    }

    pub fn to_env_example(&self) -> String {
        if self.secrets.is_empty() {
            return "# No secrets defined in this relay project.\n".to_string();
        }
        let mut out = String::from("# Copy to .env and fill in production secret values\n");
        for s in &self.secrets {
            if !s.env_var.trim().is_empty() {
                out.push_str(&format!("{}=replace-with-real-secret\n", s.env_var.trim()));
            }
        }
        out
    }

    /// Resolves a secret by name: checks the configured environment variable first, then falls back
    /// to the project's local development value.
    pub fn resolve_secret(&self, secret_name: &str) -> Option<String> {
        let def = self.secrets.iter().find(|s| s.name == secret_name)?;
        if !def.env_var.trim().is_empty()
            && let Ok(val) = std::env::var(def.env_var.trim())
            && !val.is_empty()
        {
            return Some(val);
        }
        if !def.local_value.is_empty() {
            Some(def.local_value.clone())
        } else {
            None
        }
    }

    pub fn normalize_paths(&mut self) {
        if self.listen_host.trim().is_empty() {
            self.listen_host = "127.0.0.1".to_string();
        }
        for route in &mut self.routes {
            let trimmed = route.path.trim();
            if trimmed.is_empty() {
                route.path = "/hooks/event".to_string();
            } else if !trimmed.starts_with('/') {
                route.path = format!("/{trimmed}");
            } else if trimmed != route.path {
                route.path = trimmed.to_string();
            }
            if route.methods.is_empty() {
                route.methods = vec!["POST".to_string()];
            }
        }
    }

    pub fn add_secret_if_missing(&mut self, name: &str, env_var: &str, local_value: &str) {
        if !self.secrets.iter().any(|s| s.name == name) {
            self.secrets.push(SecretDef {
                name: name.to_string(),
                env_var: env_var.to_string(),
                local_value: local_value.to_string(),
            });
        }
    }
}
