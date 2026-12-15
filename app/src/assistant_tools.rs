//! Webhook-aware tools exposed to the Latch Sedge AI Assistant (`read_project` and `propose_changes`).

use latch_core::config::{
    Destination, FieldMapping, FilterConfig, FilterMode, FilterOp, FilterRule, HeaderPair,
    OutboundSignConfig, RelayProject, RetryPolicy, Route, SignatureScheme, TransformConfig,
    TransformMode, VerifyConfig,
};
use latch_core::store::EventStore;
use serde_json::{Value, json};

use crate::app::LatchApp;

pub fn tools_schema() -> Value {
    json!([
        {
            "name": "read_project",
            "description": "Inspect the current Latch webhook relay project: listen host/port, all routes (verify, filter, transform, destinations, sample payloads), secret names & env vars (never secret values), and the 10 most recent captured events.",
            "input_schema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "propose_changes",
            "description": "Propose structured edits to the open Latch relay project. The user reviews and applies or rejects them unless auto-apply is enabled.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "summary": {
                        "type": "string",
                        "description": "Short plain-English summary of what this proposal sets up or fixes."
                    },
                    "changes": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "explanation": { "type": "string" },
                                "op": {
                                    "type": "string",
                                    "enum": ["add_route", "update_route", "add_secret", "set_test_payload"]
                                },
                                "route_id": { "type": "string" },
                                "name": { "type": "string" },
                                "env_var": { "type": "string" },
                                "enabled": { "type": "boolean" },
                                "path": { "type": "string" },
                                "methods": { "type": "array", "items": { "type": "string" } },
                                "sample_payload": {},
                                "payload": {},
                                "verify": { "type": "object" },
                                "filter": { "type": "object" },
                                "transform": { "type": "object" },
                                "destinations": { "type": "array", "items": { "type": "object" } }
                            },
                            "required": ["explanation", "op"]
                        }
                    }
                },
                "required": ["summary", "changes"]
            }
        }
    ])
}

pub fn read_project(app: &LatchApp) -> Value {
    read_project_data(&app.project, app.selected_route_idx, &app.store)
}

pub fn read_project_data(
    project: &RelayProject,
    selected_route_idx: usize,
    store: &EventStore,
) -> Value {
    // Redact local_value completely so raw secrets are never sent to an AI service.
    let secrets: Vec<Value> = project
        .secrets
        .iter()
        .map(|s| {
            json!({
                "name": s.name,
                "env_var": s.env_var,
                "has_local_dev_value": !s.local_value.is_empty(),
            })
        })
        .collect();

    let recent_events: Vec<Value> = store
        .list()
        .into_iter()
        .take(10)
        .map(|ev| {
            let deliveries: Vec<Value> = ev
                .deliveries
                .iter()
                .map(|d| {
                    json!({
                        "destination": d.destination_name,
                        "url": d.url,
                        "attempts": d.attempts,
                        "status_code": d.status_code,
                        "success": d.success,
                        "error": d.error,
                    })
                })
                .collect();
            json!({
                "id": ev.id,
                "received_at": ev.received_at,
                "method": ev.method,
                "path": ev.path,
                "route_name": ev.route_name,
                "response_status": ev.response_status,
                "verify_status": ev.verify_status.label(),
                "verify_detail": ev.verify_detail,
                "filter_status": ev.filter_status.label(),
                "filter_detail": ev.filter_detail,
                "is_duplicate": ev.is_duplicate,
                "dead_letter": ev.dead_letter,
                "deliveries": deliveries,
            })
        })
        .collect();

    json!({
        "name": project.name,
        "description": project.description,
        "listen_host": project.listen_host,
        "listen_port": project.listen_port,
        "selected_route_index": selected_route_idx,
        "secrets": secrets,
        "routes": project.routes,
        "recent_events": recent_events,
    })
}

pub fn apply_proposal(app: &mut LatchApp, input: &Value) -> Value {
    let out = apply_proposal_data(
        &mut app.project,
        &mut app.selected_route_idx,
        &mut app.test_bench.payload,
        input,
    );
    app.mark_dirty();
    out
}

pub fn apply_proposal_data(
    project: &mut RelayProject,
    selected_route_idx: &mut usize,
    test_payload: &mut String,
    input: &Value,
) -> Value {
    let mut applied = Vec::new();
    let changes = input
        .get("changes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    for ch in changes {
        let op = ch.get("op").and_then(Value::as_str).unwrap_or("");
        match op {
            "add_secret" => {
                let name = ch
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("signing_secret")
                    .trim();
                let env_var = ch
                    .get("env_var")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        format!("LATCH_{}", name.to_ascii_uppercase().replace('-', "_"))
                    });
                project.add_secret_if_missing(name, &env_var, "");
                applied.push(format!("Added secret '{name}' ({env_var})"));
            }
            "set_test_payload" => {
                if let Some(raw) = ch.get("payload").or_else(|| ch.get("sample_payload")) {
                    *test_payload = value_to_pretty_json_string(raw);
                    applied.push("Updated Test & re-sign payload".to_owned());
                }
            }
            "add_route" => {
                let mut route = Route::default();
                patch_route(&mut route, &ch);
                let name = route.name.clone();
                let path = route.path.clone();
                project.routes.push(route);
                *selected_route_idx = project.routes.len() - 1;
                applied.push(format!("Added route '{name}' ({path})"));
            }
            "update_route" => {
                let idx = find_target_route_idx(project, *selected_route_idx, &ch);
                if let Some(i) = idx
                    && let Some(route) = project.routes.get_mut(i)
                {
                    patch_route(route, &ch);
                    *selected_route_idx = i;
                    applied.push(format!("Updated route '{}' ({})", route.name, route.path));
                }
            }
            _ => {}
        }
    }

    project.normalize_paths();
    json!({ "ok": true, "applied": applied })
}

fn find_target_route_idx(
    project: &RelayProject,
    selected_idx: usize,
    ch: &Value,
) -> Option<usize> {
    if let Some(rid) = ch.get("route_id").and_then(Value::as_str)
        && let Some(pos) = project.routes.iter().position(|r| r.id == rid)
    {
        return Some(pos);
    }
    if let Some(path) = ch.get("path").and_then(Value::as_str)
        && let Some(pos) = project.routes.iter().position(|r| r.path == path)
    {
        return Some(pos);
    }
    if selected_idx < project.routes.len() {
        Some(selected_idx)
    } else if !project.routes.is_empty() {
        Some(0)
    } else {
        None
    }
}

fn value_to_pretty_json_string(v: &Value) -> String {
    match v {
        Value::String(s) => serde_json::from_str::<Value>(s)
            .and_then(|parsed| serde_json::to_string_pretty(&parsed))
            .unwrap_or_else(|_| s.clone()),
        other => serde_json::to_string_pretty(other).unwrap_or_else(|_| "{}".to_string()),
    }
}

fn patch_route(route: &mut Route, ch: &Value) {
    if let Some(name) = ch.get("name").and_then(Value::as_str) {
        route.name = name.to_owned();
    }
    if let Some(enabled) = ch.get("enabled").and_then(Value::as_bool) {
        route.enabled = enabled;
    }
    if let Some(path) = ch.get("path").and_then(Value::as_str) {
        route.path = path.to_owned();
    }
    if let Some(methods) = ch.get("methods").and_then(Value::as_array) {
        let list: Vec<String> = methods
            .iter()
            .filter_map(Value::as_str)
            .map(|m| m.to_ascii_uppercase())
            .collect();
        if !list.is_empty() {
            route.methods = list;
        }
    }
    if let Some(sample) = ch.get("sample_payload") {
        route.sample_payload = value_to_pretty_json_string(sample);
    }
    if let Some(v) = ch.get("verify") {
        patch_verify(&mut route.verify, v);
    }
    if let Some(f) = ch.get("filter") {
        patch_filter(&mut route.filter, f);
    }
    if let Some(t) = ch.get("transform") {
        patch_transform(&mut route.transform, t);
    }
    if let Some(ds) = ch.get("destinations").and_then(Value::as_array) {
        route.destinations = ds.iter().map(parse_destination).collect();
    }
}

fn parse_scheme(s: &str) -> SignatureScheme {
    match s.trim().to_ascii_lowercase().as_str() {
        "hmac-sha256-hex" | "hmac_sha256_hex" | "hmac-hex" => SignatureScheme::HmacSha256Hex,
        "timestamped-hmac" | "timestamped_hmac" => SignatureScheme::TimestampedHmac,
        "standard-webhooks" | "standard_webhooks" => SignatureScheme::StandardWebhooks,
        "bearer-token" | "bearer_token" | "bearer" => SignatureScheme::BearerToken,
        _ => SignatureScheme::None,
    }
}

fn patch_verify(v: &mut VerifyConfig, obj: &Value) {
    if let Some(s) = obj.get("scheme").and_then(Value::as_str) {
        v.scheme = parse_scheme(s);
    }
    if let Some(h) = obj.get("header").and_then(Value::as_str) {
        v.header = h.to_owned();
    }
    if let Some(p) = obj.get("prefix").and_then(Value::as_str) {
        v.prefix = p.to_owned();
    }
    if let Some(sec) = obj.get("secret_name").and_then(Value::as_str) {
        v.secret_name = sec.to_owned();
    }
    if let Some(tol) = obj.get("tolerance_secs").and_then(Value::as_u64) {
        v.tolerance_secs = tol;
    }
    if let Some(idem) = obj.get("idempotency_header").and_then(Value::as_str) {
        v.idempotency_header = idem.to_owned();
    }
}

fn patch_filter(f: &mut FilterConfig, obj: &Value) {
    if let Some(en) = obj.get("enabled").and_then(Value::as_bool) {
        f.enabled = en;
    }
    if let Some(mode) = obj.get("mode").and_then(Value::as_str) {
        f.mode = if mode.eq_ignore_ascii_case("any") {
            FilterMode::Any
        } else {
            FilterMode::All
        };
    }
    if let Some(rules) = obj.get("rules").and_then(Value::as_array) {
        f.rules = rules
            .iter()
            .map(|r| {
                let op = match r
                    .get("op")
                    .and_then(Value::as_str)
                    .unwrap_or("equals")
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "not-equals" | "not_equals" => FilterOp::NotEquals,
                    "contains" => FilterOp::Contains,
                    "exists" => FilterOp::Exists,
                    "greater-than" | "greater_than" => FilterOp::GreaterThan,
                    "less-than" | "less_than" => FilterOp::LessThan,
                    _ => FilterOp::Equals,
                };
                FilterRule {
                    path: r.get("path").and_then(Value::as_str).unwrap_or("").to_owned(),
                    op,
                    value: r.get("value").and_then(Value::as_str).unwrap_or("").to_owned(),
                }
            })
            .collect();
    }
}

fn patch_transform(t: &mut TransformConfig, obj: &Value) {
    if let Some(mode) = obj.get("mode").and_then(Value::as_str) {
        t.mode = match mode.trim().to_ascii_lowercase().as_str() {
            "field-map" | "field_map" => TransformMode::FieldMap,
            "json-template" | "json_template" => TransformMode::JsonTemplate,
            _ => TransformMode::PassThrough,
        };
    }
    if let Some(mappings) = obj.get("mappings").and_then(Value::as_array) {
        t.mappings = mappings
            .iter()
            .map(|m| FieldMapping {
                key: m.get("key").and_then(Value::as_str).unwrap_or("").to_owned(),
                template: m
                    .get("template")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
            })
            .collect();
    }
    if let Some(tmpl) = obj.get("template_json") {
        t.template_json = value_to_pretty_json_string(tmpl);
    }
}

fn parse_destination(obj: &Value) -> Destination {
    let mut dest = Destination::default();
    if let Some(n) = obj.get("name").and_then(Value::as_str) {
        dest.name = n.to_owned();
    }
    if let Some(en) = obj.get("enabled").and_then(Value::as_bool) {
        dest.enabled = en;
    }
    if let Some(u) = obj.get("url").and_then(Value::as_str) {
        dest.url = u.to_owned();
    }
    if let Some(m) = obj.get("method").and_then(Value::as_str) {
        dest.method = m.to_ascii_uppercase();
    }
    if let Some(t) = obj.get("timeout_ms").and_then(Value::as_u64) {
        dest.timeout_ms = t;
    }
    if let Some(hdrs) = obj.get("headers").and_then(Value::as_array) {
        dest.headers = hdrs
            .iter()
            .map(|h| HeaderPair {
                name: h.get("name").and_then(Value::as_str).unwrap_or("").to_owned(),
                value: h.get("value").and_then(Value::as_str).unwrap_or("").to_owned(),
            })
            .collect();
    }
    if let Some(os) = obj.get("outbound_sign") {
        dest.outbound_sign = OutboundSignConfig {
            enabled: os.get("enabled").and_then(Value::as_bool).unwrap_or(false),
            scheme: os
                .get("scheme")
                .and_then(Value::as_str)
                .map(parse_scheme)
                .unwrap_or(SignatureScheme::StandardWebhooks),
            header: os
                .get("header")
                .and_then(Value::as_str)
                .unwrap_or("webhook-signature")
                .to_owned(),
            prefix: os
                .get("prefix")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            secret_name: os
                .get("secret_name")
                .and_then(Value::as_str)
                .unwrap_or("signing_secret")
                .to_owned(),
        };
    }
    if let Some(r) = obj.get("retry") {
        dest.retry = RetryPolicy {
            max_attempts: r.get("max_attempts").and_then(Value::as_u64).unwrap_or(3) as u32,
            initial_backoff_ms: r
                .get("initial_backoff_ms")
                .and_then(Value::as_u64)
                .unwrap_or(500),
            max_backoff_ms: r
                .get("max_backoff_ms")
                .and_then(Value::as_u64)
                .unwrap_or(10_000),
        };
    }
    dest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_project_redacts_local_secrets() {
        let proj = RelayProject::default();
        let store = EventStore::in_memory();
        let out = read_project_data(&proj, 0, &store);
        let serialized = out.to_string();
        assert!(!serialized.contains("whsec_bGF0Y2gtZGV2LXNlY3JldC1rZXktMzItYnl0ZXM="));
        assert_eq!(out["secrets"][0]["name"], "signing_secret");
        assert_eq!(out["secrets"][0]["has_local_dev_value"], true);
    }

    #[test]
    fn apply_proposal_adds_updates_and_sets_payload() {
        let mut proj = RelayProject::default();
        let mut sel = 0usize;
        let mut bench_payload = String::new();

        let proposal = json!({
            "summary": "Add verified billing route",
            "changes": [
                {
                    "explanation": "Register billing secret",
                    "op": "add_secret",
                    "name": "billing_secret",
                    "env_var": "LATCH_BILLING_SECRET"
                },
                {
                    "explanation": "Add billing route",
                    "op": "add_route",
                    "name": "Billing hooks",
                    "path": "/hooks/billing",
                    "verify": {
                        "scheme": "standard-webhooks",
                        "secret_name": "billing_secret"
                    },
                    "transform": {
                        "mode": "field-map",
                        "mappings": [
                            { "key": "event", "template": "{{body.type}}" }
                        ]
                    },
                    "destinations": [
                        { "name": "Worker", "url": "http://127.0.0.1:4100/billing", "enabled": true }
                    ]
                },
                {
                    "explanation": "Update first route name",
                    "op": "update_route",
                    "path": "/hooks/orders",
                    "name": "Orders v2"
                },
                {
                    "explanation": "Load sample test JSON",
                    "op": "set_test_payload",
                    "payload": { "type": "invoice.paid", "total": 99 }
                }
            ]
        });

        let res = apply_proposal_data(&mut proj, &mut sel, &mut bench_payload, &proposal);
        assert_eq!(res["ok"], true);
        assert_eq!(proj.routes.len(), 2);
        assert_eq!(proj.routes[0].name, "Orders v2");
        assert_eq!(proj.routes[1].path, "/hooks/billing");
        assert_eq!(proj.routes[1].verify.scheme, SignatureScheme::StandardWebhooks);
        assert_eq!(proj.routes[1].transform.mode, TransformMode::FieldMap);
        assert_eq!(proj.routes[1].destinations.len(), 1);
        assert!(proj.secrets.iter().any(|s| s.name == "billing_secret"));
        assert!(bench_payload.contains("invoice.paid"));
    }
}
