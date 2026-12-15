//! Deployment bundle and verified webhook handler code generators.

use crate::config::{Route, SignatureScheme};

pub fn generate_dockerfile(binary_name: &str) -> String {
    format!(
        r#"# Build stage
FROM rust:1.86-slim AS builder
WORKDIR /app
COPY . .
RUN cargo build --release --bin {binary_name}

# Runtime stage
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=builder /app/target/release/{binary_name} /usr/local/bin/{binary_name}
COPY relay.toml /etc/latch/relay.toml
EXPOSE 8787
ENTRYPOINT ["{binary_name}", "run", "/etc/latch/relay.toml", "--host", "0.0.0.0", "--port", "8787"]
"#
    )
}

pub fn generate_compose(port: u16) -> String {
    format!(
        r#"services:
  latch-relay:
    build: .
    container_name: latch-relay
    restart: unless-stopped
    env_file:
      - .env
    ports:
      - "{port}:8787"
    volumes:
      - ./relay.toml:/etc/latch/relay.toml:ro
      - latch-data:/var/lib/latch
    command: ["run", "/etc/latch/relay.toml", "--host", "0.0.0.0", "--port", "8787", "--log", "/var/lib/latch/events.jsonl"]

volumes:
  latch-data:
"#
    )
}

pub fn generate_systemd_unit(port: u16) -> String {
    format!(
        r#"[Unit]
Description=Latch Webhook Relay
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
EnvironmentFile=/etc/latch/.env
ExecStart=/usr/local/bin/latch-relay run /etc/latch/relay.toml --host 0.0.0.0 --port {port} --log /var/lib/latch/events.jsonl
Restart=on-failure
RestartSec=3

[Install]
WantedBy=multi-user.target
"#
    )
}

fn secret_env_hint(route: &Route) -> String {
    if route.verify.secret_name.trim().is_empty() {
        "WEBHOOK_SECRET".to_string()
    } else {
        format!(
            "LATCH_{}",
            route.verify.secret_name.trim().to_ascii_uppercase().replace('-', "_")
        )
    }
}

pub fn generate_handler_rust(route: &Route) -> String {
    let env_name = secret_env_hint(route);
    let path = &route.path;
    let header = if route.verify.header.is_empty() {
        route.verify.scheme.default_header()
    } else {
        route.verify.header.as_str()
    };
    let verify_block = match route.verify.scheme {
        SignatureScheme::None => {
            "    // Signature check disabled on this route; parse JSON directly.".to_string()
        }
        SignatureScheme::HmacSha256Hex => format!(
            r#"    let secret = std::env::var("{env_name}").unwrap_or_default();
    let provided = headers
        .get("{header}")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .strip_prefix("{prefix}")
        .unwrap_or("");
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(&raw_body);
    let expected = hex::encode(mac.finalize().into_bytes());
    if provided.as_bytes().ct_eq(expected.as_bytes()).unwrap_u8() != 1 {{
        return StatusCode::UNAUTHORIZED;
    }}"#,
            prefix = route.verify.prefix
        ),
        SignatureScheme::TimestampedHmac => format!(
            r#"    let secret = std::env::var("{env_name}").unwrap_or_default();
    let hdr = headers.get("{header}").and_then(|v| v.to_str().ok()).unwrap_or("");
    let (mut ts, mut v1) = (None, "");
    for part in hdr.split(',') {{
        if let Some(t) = part.trim().strip_prefix("t=") {{ ts = t.parse::<i64>().ok(); }}
        if let Some(s) = part.trim().strip_prefix("v1=") {{ v1 = s; }}
    }}
    let Some(ts) = ts else {{ return StatusCode::UNAUTHORIZED; }};
    let mut msg = format!("{{ts}}.").into_bytes();
    msg.extend_from_slice(&raw_body);
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(&msg);
    let expected = hex::encode(mac.finalize().into_bytes());
    if v1.as_bytes().ct_eq(expected.as_bytes()).unwrap_u8() != 1 {{
        return StatusCode::UNAUTHORIZED;
    }}"#
        ),
        SignatureScheme::StandardWebhooks => format!(
            r#"    let secret = std::env::var("{env_name}").unwrap_or_default();
    let id = headers.get("webhook-id").and_then(|v| v.to_str().ok()).unwrap_or("");
    let ts = headers.get("webhook-timestamp").and_then(|v| v.to_str().ok()).unwrap_or("");
    let sig = headers.get("webhook-signature").and_then(|v| v.to_str().ok()).unwrap_or("");
    let mut msg = format!("{{id}}.{{ts}}.").into_bytes();
    msg.extend_from_slice(&raw_body);
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(&msg);
    let expected = format!("v1,{{}}", base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes()));
    if sig.as_bytes().ct_eq(expected.as_bytes()).unwrap_u8() != 1 {{
        return StatusCode::UNAUTHORIZED;
    }}"#
        ),
        SignatureScheme::BearerToken => format!(
            r#"    let secret = std::env::var("{env_name}").unwrap_or_default();
    let provided = headers.get("{header}").and_then(|v| v.to_str().ok()).unwrap_or("");
    let expected = format!("{prefix}{{secret}}");
    if provided.as_bytes().ct_eq(expected.as_bytes()).unwrap_u8() != 1 {{
        return StatusCode::UNAUTHORIZED;
    }}"#,
            prefix = route.verify.prefix
        ),
    };

    format!(
        r#"// Axum receiver for {name} ({path})
// Reads raw bytes BEFORE JSON parsing so signature verification never breaks.
use axum::{{body::Bytes, http::{{HeaderMap, StatusCode}}, routing::post, Router}};
use hmac::{{Hmac, Mac}};
use sha2::Sha256;
use subtle::ConstantTimeEq;

async fn handle_webhook(headers: HeaderMap, raw_body: Bytes) -> StatusCode {{
{verify_block}

    let Ok(payload): Result<serde_json::Value, _> = serde_json::from_slice(&raw_body) else {{
        return StatusCode::BAD_REQUEST;
    }};
    println!("Accepted webhook on {path}: {{payload}}");
    StatusCode::OK
}}

pub fn router() -> Router {{
    Router::new().route("{path}", post(handle_webhook))
}}
"#,
        name = route.name
    )
}

pub fn generate_handler_typescript(route: &Route) -> String {
    let env_name = secret_env_hint(route);
    let path = &route.path;
    let header = if route.verify.header.is_empty() {
        route.verify.scheme.default_header()
    } else {
        route.verify.header.as_str()
    };
    let verify_block = match route.verify.scheme {
        SignatureScheme::None => "  // Signature check disabled on this route.".to_string(),
        SignatureScheme::HmacSha256Hex => format!(
            r#"  const secret = process.env.{env_name} ?? "";
  const headerVal = String(req.headers["{header}"] ?? "");
  const provided = headerVal.startsWith("{prefix}") ? headerVal.slice({plen}) : headerVal;
  const expected = crypto.createHmac("sha256", secret).update(rawBody).digest("hex");
  if (!safeEqual(provided, expected)) return res.status(401).send("Invalid signature");"#,
            prefix = route.verify.prefix,
            plen = route.verify.prefix.len()
        ),
        SignatureScheme::TimestampedHmac => format!(
            r#"  const secret = process.env.{env_name} ?? "";
  const headerVal = String(req.headers["{header}"] ?? "");
  const parts = Object.fromEntries(headerVal.split(",").map((p) => p.trim().split("=")));
  const expected = crypto.createHmac("sha256", secret).update(`${{parts.t}}.`).update(rawBody).digest("hex");
  if (!parts.t || !safeEqual(parts.v1 ?? "", expected)) return res.status(401).send("Invalid signature");"#
        ),
        SignatureScheme::StandardWebhooks => format!(
            r#"  const secret = process.env.{env_name} ?? "";
  const id = String(req.headers["webhook-id"] ?? "");
  const ts = String(req.headers["webhook-timestamp"] ?? "");
  const sig = String(req.headers["webhook-signature"] ?? "");
  const expected = "v1," + crypto.createHmac("sha256", secret).update(`${{id}}.${{ts}}.`).update(rawBody).digest("base64");
  if (!safeEqual(sig, expected)) return res.status(401).send("Invalid signature");"#
        ),
        SignatureScheme::BearerToken => format!(
            r#"  const expected = "{prefix}" + (process.env.{env_name} ?? "");
  const provided = String(req.headers["{header}"] ?? "");
  if (!safeEqual(provided, expected)) return res.status(401).send("Unauthorized");"#,
            prefix = route.verify.prefix
        ),
    };

    format!(
        r#"// Express / Node receiver for {name} ({path})
import crypto from "node:crypto";
import express from "express";

const app = express();

function safeEqual(a: string, b: string): boolean {{
  const ab = Buffer.from(a);
  const bb = Buffer.from(b);
  return ab.length === bb.length && crypto.timingSafeEqual(ab, bb);
}}

app.post("{path}", express.raw({{ type: "application/json" }}), (req, res) => {{
  const rawBody = req.body as Buffer;
{verify_block}

  const payload = JSON.parse(rawBody.toString("utf8"));
  console.log("Accepted webhook on {path}", payload);
  res.status(200).json({{ ok: true }});
}});
"#,
        name = route.name
    )
}

pub fn generate_handler_python(route: &Route) -> String {
    let env_name = secret_env_hint(route);
    let path = &route.path;
    let header = if route.verify.header.is_empty() {
        route.verify.scheme.default_header()
    } else {
        route.verify.header.as_str()
    };
    let verify_block = match route.verify.scheme {
        SignatureScheme::None => "    # Signature check disabled on this route.".to_string(),
        SignatureScheme::HmacSha256Hex => format!(
            r#"    secret = os.environ.get("{env_name}", "").encode()
    provided = request.headers.get("{header}", "").removeprefix("{prefix}")
    expected = hmac.new(secret, raw_body, hashlib.sha256).hexdigest()
    if not hmac.compare_digest(provided, expected):
        raise HTTPException(status_code=401, detail="Invalid signature")"#,
            prefix = route.verify.prefix
        ),
        SignatureScheme::TimestampedHmac => format!(
            r#"    secret = os.environ.get("{env_name}", "").encode()
    hdr = request.headers.get("{header}", "")
    parts = dict(item.strip().split("=", 1) for item in hdr.split(",") if "=" in item)
    ts = parts.get("t", "")
    expected = hmac.new(secret, f"{{ts}}.".encode() + raw_body, hashlib.sha256).hexdigest()
    if not ts or not hmac.compare_digest(parts.get("v1", ""), expected):
        raise HTTPException(status_code=401, detail="Invalid signature")"#
        ),
        SignatureScheme::StandardWebhooks => format!(
            r#"    secret = os.environ.get("{env_name}", "").encode()
    msg_id = request.headers.get("webhook-id", "")
    ts = request.headers.get("webhook-timestamp", "")
    sig = request.headers.get("webhook-signature", "")
    digest = hmac.new(secret, f"{{msg_id}}.{{ts}}.".encode() + raw_body, hashlib.sha256).digest()
    expected = "v1," + base64.b64encode(digest).decode()
    if not hmac.compare_digest(sig, expected):
        raise HTTPException(status_code=401, detail="Invalid signature")"#
        ),
        SignatureScheme::BearerToken => format!(
            r#"    expected = "{prefix}" + os.environ.get("{env_name}", "")
    provided = request.headers.get("{header}", "")
    if not hmac.compare_digest(provided, expected):
        raise HTTPException(status_code=401, detail="Unauthorized")"#,
            prefix = route.verify.prefix
        ),
    };

    format!(
        r#"# FastAPI receiver for {name} ({path})
import base64
import hashlib
import hmac
import json
import os
from fastapi import FastAPI, HTTPException, Request

app = FastAPI()

@app.post("{path}")
async def handle_webhook(request: Request):
    raw_body = await request.body()
{verify_block}

    payload = json.loads(raw_body)
    print("Accepted webhook on {path}:", payload)
    return {{"ok": True}}
"#,
        name = route.name
    )
}
