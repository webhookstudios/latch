//! Automated webhook contract verification against a live receiver endpoint.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::config::{RelayProject, Route, SignatureScheme};
use crate::crypto::sign_headers;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContractCheck {
    pub name: String,
    pub passed: bool,
    pub expected: String,
    pub actual: String,
}

fn send_raw(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: &str,
) -> Result<(u16, u64), String> {
    let started = Instant::now();
    let req_bytes = body.as_bytes();
    let resp = match method.to_ascii_uppercase().as_str() {
        "PUT" => {
            let mut r = agent.put(url).header("content-type", "application/json");
            for (k, v) in headers {
                r = r.header(k, v);
            }
            r.send(req_bytes)
        }
        "PATCH" => {
            let mut r = agent.patch(url).header("content-type", "application/json");
            for (k, v) in headers {
                r = r.header(k, v);
            }
            r.send(req_bytes)
        }
        _ => {
            let mut r = agent.post(url).header("content-type", "application/json");
            for (k, v) in headers {
                r = r.header(k, v);
            }
            r.send(req_bytes)
        }
    };
    let ms = started.elapsed().as_millis() as u64;
    match resp {
        Ok(r) => Ok((r.status().as_u16(), ms)),
        Err(ureq::Error::StatusCode(code)) => Ok((code, ms)),
        Err(e) => Err(e.to_string()),
    }
}

/// Runs automated security, latency, and idempotency checks against `target_url`.
pub fn run_contract_checks(
    project: &RelayProject,
    route: &Route,
    target_url: &str,
) -> Vec<ContractCheck> {
    let mut checks = Vec::new();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(6)))
        .http_status_as_error(false)
        .build()
        .into();

    let method = route
        .methods
        .first()
        .map(String::as_str)
        .unwrap_or("POST");
    let body = if route.sample_payload.trim().is_empty() {
        "{}"
    } else {
        route.sample_payload.as_str()
    };
    let secret = project
        .resolve_secret(&route.verify.secret_name)
        .unwrap_or_default();
    let now = chrono::Utc::now().timestamp();
    let event_id = format!("evt_verify_{}", uuid::Uuid::new_v4());

    let mut valid_headers = sign_headers(
        route.verify.scheme,
        &route.verify.header,
        &route.verify.prefix,
        &secret,
        body.as_bytes(),
        now,
        &event_id,
    );
    if !route.verify.idempotency_header.trim().is_empty()
        && !valid_headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case(&route.verify.idempotency_header))
    {
        valid_headers.push((route.verify.idempotency_header.clone(), event_id.clone()));
    }

    // 1. Valid signed delivery and fast response time (< 3000ms)
    match send_raw(&agent, method, target_url, &valid_headers, body) {
        Ok((status, ms)) => {
            let ok = (200..300).contains(&status) && ms <= 3000;
            checks.push(ContractCheck {
                name: "Valid signed webhook accepted quickly".to_string(),
                passed: ok,
                expected: "HTTP 2xx within 3000 ms".to_string(),
                actual: format!("HTTP {status} in {ms} ms"),
            });
        }
        Err(e) => {
            checks.push(ContractCheck {
                name: "Valid signed webhook accepted quickly".to_string(),
                passed: false,
                expected: "HTTP 2xx within 3000 ms".to_string(),
                actual: format!("Request failed: {e}"),
            });
            return checks;
        }
    }

    // 2. Tampered body or invalid token rejection
    if route.verify.scheme != SignatureScheme::None {
        let (check_title, test_headers, test_body) =
            if route.verify.scheme == SignatureScheme::BearerToken {
                let hdr_name = if route.verify.header.trim().is_empty() {
                    route.verify.scheme.default_header().to_string()
                } else {
                    route.verify.header.clone()
                };
                let bad_headers = vec![(hdr_name, format!("{}wrong_token", route.verify.prefix))];
                ("Invalid bearer token rejected", bad_headers, body.to_string())
            } else {
                ("Tampered payload rejected", valid_headers.clone(), format!("{body} "))
            };
        match send_raw(&agent, method, target_url, &test_headers, &test_body) {
            Ok((status, ms)) => {
                let ok = status == 401 || status == 403;
                checks.push(ContractCheck {
                    name: check_title.to_string(),
                    passed: ok,
                    expected: "HTTP 401 or 403".to_string(),
                    actual: format!("HTTP {status} in {ms} ms"),
                });
            }
            Err(e) => checks.push(ContractCheck {
                name: check_title.to_string(),
                passed: false,
                expected: "HTTP 401 or 403".to_string(),
                actual: format!("Request failed: {e}"),
            }),
        }
    }

    // 3. Expired timestamp rejection (for timestamped schemes)
    if route.verify.scheme.uses_timestamp() {
        let stale_ts = now - (route.verify.tolerance_secs.max(60) as i64 + 3600);
        let stale_headers = sign_headers(
            route.verify.scheme,
            &route.verify.header,
            &route.verify.prefix,
            &secret,
            body.as_bytes(),
            stale_ts,
            &format!("evt_stale_{}", uuid::Uuid::new_v4()),
        );
        match send_raw(&agent, method, target_url, &stale_headers, body) {
            Ok((status, ms)) => {
                let ok = status == 401 || status == 403;
                checks.push(ContractCheck {
                    name: "Expired timestamp rejected".to_string(),
                    passed: ok,
                    expected: "HTTP 401 or 403".to_string(),
                    actual: format!("HTTP {status} in {ms} ms"),
                });
            }
            Err(e) => checks.push(ContractCheck {
                name: "Expired timestamp rejected".to_string(),
                passed: false,
                expected: "HTTP 401 or 403".to_string(),
                actual: format!("Request failed: {e}"),
            }),
        }
    }

    // 4. Duplicate event ID handled gracefully (returns 2xx without crashing)
    match send_raw(&agent, method, target_url, &valid_headers, body) {
        Ok((status, ms)) => {
            let ok = (200..300).contains(&status);
            checks.push(ContractCheck {
                name: "Duplicate delivery returns 2xx idempotently".to_string(),
                passed: ok,
                expected: "HTTP 2xx".to_string(),
                actual: format!("HTTP {status} in {ms} ms"),
            });
        }
        Err(e) => checks.push(ContractCheck {
            name: "Duplicate delivery returns 2xx idempotently".to_string(),
            passed: false,
            expected: "HTTP 2xx".to_string(),
            actual: format!("Request failed: {e}"),
        }),
    }

    let _ = BTreeMap::<String, String>::new();
    checks
}
