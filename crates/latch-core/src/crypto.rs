//! Constant-time webhook signature creation and verification over raw request bytes.

use std::collections::BTreeMap;

use base64::Engine as _;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;

use crate::config::{SignatureScheme, VerifyConfig};
use crate::store::VerifyStatus;

type HmacSha256 = Hmac<Sha256>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifyResult {
    pub status: VerifyStatus,
    pub detail: String,
}

fn header_ci<'a>(headers: &'a BTreeMap<String, String>, name: &str) -> Option<&'a str> {
    let target = name.trim();
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(target))
        .map(|(_, v)| v.as_str())
}

fn decode_standard_webhooks_key(secret: &str) -> Vec<u8> {
    if let Some(rest) = secret.strip_prefix("whsec_")
        && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(rest.trim())
        && !bytes.is_empty()
    {
        return bytes;
    }
    secret.as_bytes().to_vec()
}

fn hmac_sha256_bytes(key: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
    let mut mac = HmacSha256::new_from_slice(key)
        .map_err(|_| "Secret key could not be used for HMAC-SHA256".to_string())?;
    mac.update(data);
    Ok(mac.finalize().into_bytes().to_vec())
}

fn constant_time_str_eq(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

/// Computes signing headers for an outgoing or test webhook over exact raw body bytes.
pub fn sign_headers(
    scheme: SignatureScheme,
    header_name: &str,
    prefix: &str,
    secret: &str,
    raw_body: &[u8],
    now_unix: i64,
    event_id: &str,
) -> Vec<(String, String)> {
    match scheme {
        SignatureScheme::None => Vec::new(),
        SignatureScheme::HmacSha256Hex => {
            let hdr = if header_name.trim().is_empty() {
                scheme.default_header()
            } else {
                header_name.trim()
            };
            let Ok(mac) = hmac_sha256_bytes(secret.as_bytes(), raw_body) else {
                return Vec::new();
            };
            let hex_sig = hex::encode(mac);
            vec![(hdr.to_string(), format!("{prefix}{hex_sig}"))]
        }
        SignatureScheme::TimestampedHmac => {
            let hdr = if header_name.trim().is_empty() {
                scheme.default_header()
            } else {
                header_name.trim()
            };
            let mut msg = format!("{now_unix}.").into_bytes();
            msg.extend_from_slice(raw_body);
            let Ok(mac) = hmac_sha256_bytes(secret.as_bytes(), &msg) else {
                return Vec::new();
            };
            let hex_sig = hex::encode(mac);
            vec![(hdr.to_string(), format!("{prefix}t={now_unix},v1={hex_sig}"))]
        }
        SignatureScheme::StandardWebhooks => {
            let key = decode_standard_webhooks_key(secret);
            let mut msg = format!("{event_id}.{now_unix}.").into_bytes();
            msg.extend_from_slice(raw_body);
            let Ok(mac) = hmac_sha256_bytes(&key, &msg) else {
                return Vec::new();
            };
            let b64 = base64::engine::general_purpose::STANDARD.encode(mac);
            vec![
                ("webhook-id".to_string(), event_id.to_string()),
                ("webhook-timestamp".to_string(), now_unix.to_string()),
                ("webhook-signature".to_string(), format!("v1,{b64}")),
            ]
        }
        SignatureScheme::BearerToken => {
            let hdr = if header_name.trim().is_empty() {
                scheme.default_header()
            } else {
                header_name.trim()
            };
            vec![(hdr.to_string(), format!("{prefix}{secret}"))]
        }
    }
}

/// Verifies an incoming webhook request against `cfg` using exact raw body bytes.
pub fn verify_request(
    cfg: &VerifyConfig,
    secret: Option<&str>,
    headers: &BTreeMap<String, String>,
    raw_body: &[u8],
    now_unix: i64,
) -> VerifyResult {
    if cfg.scheme == SignatureScheme::None {
        return VerifyResult {
            status: VerifyStatus::Skipped,
            detail: "Signature check turned off for this route".to_string(),
        };
    }

    let Some(secret) = secret.filter(|s| !s.is_empty()) else {
        return VerifyResult {
            status: VerifyStatus::Failed,
            detail: format!(
                "Secret '{}' has no value set (add an env var or local dev value)",
                cfg.secret_name
            ),
        };
    };

    match cfg.scheme {
        SignatureScheme::None => unreachable!(),
        SignatureScheme::HmacSha256Hex => {
            let hdr_name = if cfg.header.trim().is_empty() {
                cfg.scheme.default_header()
            } else {
                cfg.header.trim()
            };
            let Some(val) = header_ci(headers, hdr_name) else {
                return VerifyResult {
                    status: VerifyStatus::Failed,
                    detail: format!("Missing signature header '{hdr_name}'"),
                };
            };
            let candidate = val.strip_prefix(&cfg.prefix).unwrap_or(val).trim();
            let Ok(expected_bytes) = hmac_sha256_bytes(secret.as_bytes(), raw_body) else {
                return VerifyResult {
                    status: VerifyStatus::Failed,
                    detail: "Failed to initialize HMAC".to_string(),
                };
            };
            let expected_hex = hex::encode(expected_bytes);
            if constant_time_str_eq(&candidate.to_ascii_lowercase(), &expected_hex) {
                VerifyResult {
                    status: VerifyStatus::Valid,
                    detail: format!("Verified HMAC-SHA256 via '{hdr_name}'"),
                }
            } else {
                VerifyResult {
                    status: VerifyStatus::Failed,
                    detail: format!("HMAC-SHA256 mismatch on '{hdr_name}'"),
                }
            }
        }
        SignatureScheme::TimestampedHmac => {
            let hdr_name = if cfg.header.trim().is_empty() {
                cfg.scheme.default_header()
            } else {
                cfg.header.trim()
            };
            let Some(val) = header_ci(headers, hdr_name) else {
                return VerifyResult {
                    status: VerifyStatus::Failed,
                    detail: format!("Missing signature header '{hdr_name}'"),
                };
            };
            let raw_val = val.strip_prefix(&cfg.prefix).unwrap_or(val).trim();
            let mut ts: Option<i64> = None;
            let mut sigs: Vec<String> = Vec::new();
            for part in raw_val.split(',') {
                let part = part.trim();
                if let Some(t) = part.strip_prefix("t=") {
                    ts = t.trim().parse::<i64>().ok();
                } else if let Some(v1) = part.strip_prefix("v1=") {
                    sigs.push(v1.trim().to_ascii_lowercase());
                }
            }
            let Some(ts_val) = ts else {
                return VerifyResult {
                    status: VerifyStatus::Failed,
                    detail: format!("Missing 't=' timestamp inside '{hdr_name}'"),
                };
            };
            if cfg.tolerance_secs > 0 {
                let age = (now_unix - ts_val).unsigned_abs();
                if age > cfg.tolerance_secs {
                    return VerifyResult {
                        status: VerifyStatus::Failed,
                        detail: format!(
                            "Timestamp expired ({age}s difference, limit is {}s)",
                            cfg.tolerance_secs
                        ),
                    };
                }
            }
            if sigs.is_empty() {
                return VerifyResult {
                    status: VerifyStatus::Failed,
                    detail: format!("Missing 'v1=' signature inside '{hdr_name}'"),
                };
            }
            let mut msg = format!("{ts_val}.").into_bytes();
            msg.extend_from_slice(raw_body);
            let Ok(expected_bytes) = hmac_sha256_bytes(secret.as_bytes(), &msg) else {
                return VerifyResult {
                    status: VerifyStatus::Failed,
                    detail: "Failed to initialize HMAC".to_string(),
                };
            };
            let expected_hex = hex::encode(expected_bytes);
            let matched = sigs
                .iter()
                .any(|sig| constant_time_str_eq(sig, &expected_hex));
            if matched {
                VerifyResult {
                    status: VerifyStatus::Valid,
                    detail: format!("Verified timestamped HMAC via '{hdr_name}'"),
                }
            } else {
                VerifyResult {
                    status: VerifyStatus::Failed,
                    detail: format!("Timestamped HMAC mismatch on '{hdr_name}'"),
                }
            }
        }
        SignatureScheme::StandardWebhooks => {
            let Some(msg_id) = header_ci(headers, "webhook-id") else {
                return VerifyResult {
                    status: VerifyStatus::Failed,
                    detail: "Missing 'webhook-id' header".to_string(),
                };
            };
            let Some(ts_raw) = header_ci(headers, "webhook-timestamp") else {
                return VerifyResult {
                    status: VerifyStatus::Failed,
                    detail: "Missing 'webhook-timestamp' header".to_string(),
                };
            };
            let Some(sig_hdr) = header_ci(headers, "webhook-signature") else {
                return VerifyResult {
                    status: VerifyStatus::Failed,
                    detail: "Missing 'webhook-signature' header".to_string(),
                };
            };
            let Ok(ts_val) = ts_raw.trim().parse::<i64>() else {
                return VerifyResult {
                    status: VerifyStatus::Failed,
                    detail: "Invalid 'webhook-timestamp' integer".to_string(),
                };
            };
            if cfg.tolerance_secs > 0 {
                let age = (now_unix - ts_val).unsigned_abs();
                if age > cfg.tolerance_secs {
                    return VerifyResult {
                        status: VerifyStatus::Failed,
                        detail: format!(
                            "Standard Webhooks timestamp expired ({age}s old, limit {}s)",
                            cfg.tolerance_secs
                        ),
                    };
                }
            }

            let key = decode_standard_webhooks_key(secret);
            let mut msg = format!("{}.{}.", msg_id.trim(), ts_val).into_bytes();
            msg.extend_from_slice(raw_body);
            let Ok(expected_bytes) = hmac_sha256_bytes(&key, &msg) else {
                return VerifyResult {
                    status: VerifyStatus::Failed,
                    detail: "Failed to initialize Standard Webhooks HMAC".to_string(),
                };
            };
            let expected_b64 = base64::engine::general_purpose::STANDARD.encode(expected_bytes);

            let matched = sig_hdr.split_whitespace().any(|entry| {
                entry
                    .strip_prefix("v1,")
                    .is_some_and(|b64| constant_time_str_eq(b64.trim(), &expected_b64))
            });
            if matched {
                VerifyResult {
                    status: VerifyStatus::Valid,
                    detail: "Verified Standard Webhooks signature".to_string(),
                }
            } else {
                VerifyResult {
                    status: VerifyStatus::Failed,
                    detail: "Standard Webhooks signature mismatch".to_string(),
                }
            }
        }
        SignatureScheme::BearerToken => {
            let hdr_name = if cfg.header.trim().is_empty() {
                cfg.scheme.default_header()
            } else {
                cfg.header.trim()
            };
            let Some(val) = header_ci(headers, hdr_name) else {
                return VerifyResult {
                    status: VerifyStatus::Failed,
                    detail: format!("Missing token header '{hdr_name}'"),
                };
            };
            let expected = format!("{}{}", cfg.prefix, secret);
            if constant_time_str_eq(val.trim(), expected.trim()) {
                VerifyResult {
                    status: VerifyStatus::Valid,
                    detail: format!("Verified bearer token via '{hdr_name}'"),
                }
            } else {
                VerifyResult {
                    status: VerifyStatus::Failed,
                    detail: format!("Token mismatch on '{hdr_name}'"),
                }
            }
        }
    }
}
