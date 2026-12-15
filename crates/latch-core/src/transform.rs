//! JSON path lookup, event filtering, and payload transformation.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::config::{FilterConfig, FilterMode, FilterOp, FilterRule, TransformConfig, TransformMode};
use crate::store::FilterStatus;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterResult {
    pub status: FilterStatus,
    pub detail: String,
}

/// Looks up a dot-separated path (with optional numeric array indices) inside a JSON value.
pub fn lookup_json_path<'a>(val: &'a Value, path: &str) -> Option<&'a Value> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Some(val);
    }
    let mut cur = val;
    for part in trimmed.split('.') {
        match cur {
            Value::Object(map) => {
                cur = map.get(part)?;
            }
            Value::Array(arr) => {
                let idx = part.parse::<usize>().ok()?;
                cur = arr.get(idx)?;
            }
            _ => return None,
        }
    }
    Some(cur)
}

fn value_as_comparable_string(v: &Value) -> String {
    match v {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn value_as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn eval_rule(rule: &FilterRule, body: &Value) -> bool {
    let found = lookup_json_path(body, &rule.path);
    match rule.op {
        FilterOp::Exists => found.is_some_and(|v| !v.is_null()),
        FilterOp::Equals => found
            .map(value_as_comparable_string)
            .is_some_and(|s| s == rule.value),
        FilterOp::NotEquals => found
            .map(value_as_comparable_string)
            .is_none_or(|s| s != rule.value),
        FilterOp::Contains => found
            .map(value_as_comparable_string)
            .is_some_and(|s| s.contains(&rule.value)),
        FilterOp::GreaterThan => {
            let Some(rhs) = rule.value.trim().parse::<f64>().ok() else {
                return false;
            };
            found.and_then(value_as_f64).is_some_and(|lhs| lhs > rhs)
        }
        FilterOp::LessThan => {
            let Some(rhs) = rule.value.trim().parse::<f64>().ok() else {
                return false;
            };
            found.and_then(value_as_f64).is_some_and(|lhs| lhs < rhs)
        }
    }
}

pub fn evaluate_filter(cfg: &FilterConfig, body: &Value) -> FilterResult {
    if !cfg.enabled || cfg.rules.is_empty() {
        return FilterResult {
            status: FilterStatus::Skipped,
            detail: "Filter turned off".to_string(),
        };
    }
    let matched = match cfg.mode {
        FilterMode::All => cfg.rules.iter().all(|r| eval_rule(r, body)),
        FilterMode::Any => cfg.rules.iter().any(|r| eval_rule(r, body)),
    };
    if matched {
        FilterResult {
            status: FilterStatus::Matched,
            detail: format!("Matched {} rule(s)", cfg.rules.len()),
        }
    } else {
        FilterResult {
            status: FilterStatus::Rejected,
            detail: "Did not match filter rules".to_string(),
        }
    }
}

fn resolve_placeholder_value(expr: &str, body: &Value, headers: &BTreeMap<String, String>) -> Option<Value> {
    let key = expr.trim();
    if key == "now" {
        return Some(Value::String(chrono::Utc::now().to_rfc3339()));
    }
    if key == "unix" {
        return Some(Value::Number(chrono::Utc::now().timestamp().into()));
    }
    if key == "uuid" {
        return Some(Value::String(uuid::Uuid::new_v4().to_string()));
    }
    if let Some(path) = key.strip_prefix("body.") {
        return lookup_json_path(body, path).cloned();
    }
    if key == "body" {
        return Some(body.clone());
    }
    if let Some(h) = key.strip_prefix("header.") {
        let found = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(h.trim()))
            .map(|(_, v)| Value::String(v.clone()));
        return found;
    }
    None
}

/// Renders a template string containing `{{body.x.y}}`, `{{header.x}}`, `{{now}}`, `{{uuid}}`.
pub fn render_template_str(
    template: &str,
    body: &Value,
    headers: &BTreeMap<String, String>,
) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("}}") {
            let expr = &after[..end];
            if let Some(val) = resolve_placeholder_value(expr, body, headers) {
                out.push_str(&value_as_comparable_string(&val));
            }
            rest = &after[end + 2..];
        } else {
            out.push_str("{{");
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn render_json_template(
    template: &str,
    body: &Value,
    headers: &BTreeMap<String, String>,
) -> Result<String, String> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        let prefix = &rest[..start];
        out.push_str(prefix);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("}}") {
            let expr = &after[..end];
            let inside_quotes = is_inside_json_string(&out);
            let resolved = resolve_placeholder_value(expr, body, headers);
            if inside_quotes {
                let text = resolved
                    .as_ref()
                    .map(value_as_comparable_string)
                    .unwrap_or_default();
                let escaped = serde_json::to_string(&text)
                    .map_err(|e| format!("Could not escape template value: {e}"))?;
                // Strip outer quotes since template already provides them.
                out.push_str(&escaped[1..escaped.len() - 1]);
            } else {
                let val = resolved.unwrap_or(Value::Null);
                let json_lit = serde_json::to_string(&val)
                    .map_err(|e| format!("Could not serialize template value: {e}"))?;
                out.push_str(&json_lit);
            }
            rest = &after[end + 2..];
        } else {
            out.push_str("{{");
            rest = after;
        }
    }
    out.push_str(rest);

    let parsed: Value = serde_json::from_str(&out)
        .map_err(|e| format!("Template did not produce valid JSON: {e}"))?;
    serde_json::to_string_pretty(&parsed)
        .map_err(|e| format!("Could not format JSON output: {e}"))
}

fn is_inside_json_string(prefix: &str) -> bool {
    let mut in_str = false;
    let mut escaped = false;
    for ch in prefix.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_str => escaped = true,
            '"' => in_str = !in_str,
            _ => {}
        }
    }
    in_str
}

/// Applies the route's transform stage to `raw_body`.
pub fn apply_transform(
    cfg: &TransformConfig,
    raw_body: &str,
    headers: &BTreeMap<String, String>,
) -> Result<String, String> {
    match cfg.mode {
        TransformMode::PassThrough => Ok(raw_body.to_string()),
        TransformMode::FieldMap => {
            let body: Value = if raw_body.trim().is_empty() {
                Value::Object(Map::new())
            } else {
                serde_json::from_str(raw_body)
                    .map_err(|e| format!("Incoming body is not valid JSON: {e}"))?
            };
            let mut out = Map::new();
            for m in &cfg.mappings {
                let key = m.key.trim();
                if key.is_empty() {
                    continue;
                }
                let tmpl = m.template.trim();
                let val = if let Some(inner) =
                    tmpl.strip_prefix("{{").and_then(|s| s.strip_suffix("}}"))
                    && !inner.contains("{{")
                {
                    resolve_placeholder_value(inner, &body, headers).unwrap_or(Value::Null)
                } else {
                    Value::String(render_template_str(&m.template, &body, headers))
                };
                out.insert(key.to_string(), val);
            }
            serde_json::to_string_pretty(&Value::Object(out))
                .map_err(|e| format!("Could not format mapped JSON: {e}"))
        }
        TransformMode::JsonTemplate => {
            let body: Value = if raw_body.trim().is_empty() {
                Value::Object(Map::new())
            } else {
                serde_json::from_str(raw_body)
                    .map_err(|e| format!("Incoming body is not valid JSON: {e}"))?
            };
            render_json_template(&cfg.template_json, &body, headers)
        }
    }
}
