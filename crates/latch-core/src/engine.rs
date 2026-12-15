//! Async HTTP webhook listener, fan-out dispatcher with retries, and test/replay helpers.

use std::collections::{BTreeMap, HashSet};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use crate::config::{Destination, RelayProject, Route, SignatureScheme};
use crate::crypto::{sign_headers, verify_request};
use crate::store::{DeliveryRecord, EventRecord, EventStore, FilterStatus, VerifyStatus};
use crate::transform::{apply_transform, evaluate_filter};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChaosOptions {
    pub tamper_signature: bool,
    pub expire_timestamp: bool,
    pub send_duplicate: bool,
}

pub type EventCallback = Arc<dyn Fn() + Send + Sync>;

pub struct RelayEngine {
    addr: SocketAddr,
    shutdown_tx: Option<oneshot::Sender<()>>,
    join_handle: Option<std::thread::JoinHandle<()>>,
    seen_ids: Arc<Mutex<HashSet<String>>>,
}

impl RelayEngine {
    pub fn start(
        project: Arc<RwLock<RelayProject>>,
        store: EventStore,
        on_event: Option<EventCallback>,
    ) -> Result<Self, String> {
        let (host, port) = {
            let p = project.read().expect("project lock poisoned");
            (p.listen_host.clone(), p.listen_port)
        };
        let bind_addr = format!("{host}:{port}");
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<SocketAddr, String>>();
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let seen_ids = Arc::new(Mutex::new(HashSet::new()));
        let seen_clone = Arc::clone(&seen_ids);

        let handle = std::thread::Builder::new()
            .name("latch-relay-server".to_string())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .worker_threads(2)
                    .build()
                {
                    Ok(r) => r,
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("Failed to start runtime: {e}")));
                        return;
                    }
                };
                rt.block_on(async move {
                    let listener = match TcpListener::bind(&bind_addr).await {
                        Ok(l) => l,
                        Err(e) => {
                            let _ = ready_tx.send(Err(format!(
                                "Could not listen on {bind_addr}: {e}"
                            )));
                            return;
                        }
                    };
                    let local_addr = match listener.local_addr() {
                        Ok(a) => a,
                        Err(e) => {
                            let _ = ready_tx.send(Err(format!("Could not read address: {e}")));
                            return;
                        }
                    };
                    let _ = ready_tx.send(Ok(local_addr));

                    let mut shutdown_rx = shutdown_rx;
                    loop {
                        tokio::select! {
                            _ = &mut shutdown_rx => {
                                break;
                            }
                            accepted = listener.accept() => {
                                let Ok((stream, _peer)) = accepted else {
                                    continue;
                                };
                                let io = TokioIo::new(stream);
                                let proj = Arc::clone(&project);
                                let st = store.clone();
                                let seen = Arc::clone(&seen_clone);
                                let cb = on_event.clone();
                                tokio::spawn(async move {
                                    let svc = service_fn(move |req: Request<Incoming>| {
                                        handle_http(
                                            req,
                                            Arc::clone(&proj),
                                            st.clone(),
                                            Arc::clone(&seen),
                                            cb.clone(),
                                        )
                                    });
                                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                                });
                            }
                        }
                    }
                });
            })
            .map_err(|e| format!("Could not spawn relay thread: {e}"))?;

        let addr = ready_rx
            .recv()
            .map_err(|_| "Relay server exited during startup".to_string())??;

        Ok(Self {
            addr,
            shutdown_tx: Some(shutdown_tx),
            join_handle: Some(handle),
            seen_ids,
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn seen_ids(&self) -> Arc<Mutex<HashSet<String>>> {
        Arc::clone(&self.seen_ids)
    }

    pub fn stop(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for RelayEngine {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

async fn handle_http(
    req: Request<Incoming>,
    project: Arc<RwLock<RelayProject>>,
    store: EventStore,
    seen_ids: Arc<Mutex<HashSet<String>>>,
    on_event: Option<EventCallback>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let method = req.method().as_str().to_ascii_uppercase();
    let path = req.uri().path().to_string();
    let mut headers = BTreeMap::new();
    for (k, v) in req.headers() {
        if let Ok(val) = v.to_str() {
            headers.insert(k.as_str().to_ascii_lowercase(), val.to_string());
        }
    }
    let body_bytes = req
        .into_body()
        .collect()
        .await
        .map(|c| c.to_bytes())
        .unwrap_or_default();

    let (status, resp_body, _record) = tokio::task::spawn_blocking(move || {
        let proj = project.read().expect("project lock poisoned").clone();
        process_incoming(
            &proj,
            &store,
            &seen_ids,
            &method,
            &path,
            headers,
            &body_bytes,
            false,
            on_event.as_ref(),
        )
    })
    .await
    .unwrap_or_else(|e| {
        (
            500,
            format!("{{\"error\":\"Internal relay error: {e}\"}}"),
            EventRecord {
                id: uuid::Uuid::new_v4().to_string(),
                received_at: chrono::Utc::now().to_rfc3339(),
                method: "POST".to_string(),
                path: "/".to_string(),
                route_id: None,
                route_name: "Error".to_string(),
                headers: BTreeMap::new(),
                raw_body: String::new(),
                transformed_body: None,
                verify_status: VerifyStatus::Skipped,
                verify_detail: String::new(),
                filter_status: FilterStatus::Skipped,
                filter_detail: String::new(),
                is_duplicate: false,
                is_test: false,
                response_status: 500,
                total_latency_ms: 0,
                deliveries: Vec::new(),
                dead_letter: false,
            },
        )
    });

    let code = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
    let resp = Response::builder()
        .status(code)
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(resp_body)))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::from_static(b"{}"))));
    Ok(resp)
}

fn find_matching_route<'a>(project: &'a RelayProject, method: &str, path: &str) -> Option<&'a Route> {
    let norm_path = if path.is_empty() { "/" } else { path };
    project.routes.iter().find(|r| {
        r.enabled
            && r.path == norm_path
            && (r.methods.is_empty()
                || r.methods
                    .iter()
                    .any(|m| m.eq_ignore_ascii_case(method)))
    })
}

fn header_ci<'a>(headers: &'a BTreeMap<String, String>, name: &str) -> Option<&'a str> {
    let target = name.trim();
    if target.is_empty() {
        return None;
    }
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(target))
        .map(|(_, v)| v.as_str())
}

/// Runs the full 5-stage webhook pipeline synchronously and records the `EventRecord`.
#[allow(clippy::too_many_arguments)]
pub fn process_incoming(
    project: &RelayProject,
    store: &EventStore,
    seen_ids: &Arc<Mutex<HashSet<String>>>,
    method: &str,
    path: &str,
    headers: BTreeMap<String, String>,
    raw_bytes: &[u8],
    is_test: bool,
    on_event: Option<&EventCallback>,
) -> (u16, String, EventRecord) {
    let started = Instant::now();
    let raw_body = String::from_utf8_lossy(raw_bytes).into_owned();
    let event_id = header_ci(&headers, "webhook-id")
        .or_else(|| header_ci(&headers, "x-event-id"))
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("evt_{}", uuid::Uuid::new_v4()));

    let Some(route) = find_matching_route(project, method, path) else {
        let rec = EventRecord {
            id: event_id,
            received_at: chrono::Utc::now().to_rfc3339(),
            method: method.to_string(),
            path: path.to_string(),
            route_id: None,
            route_name: "Unmatched".to_string(),
            headers,
            raw_body,
            transformed_body: None,
            verify_status: VerifyStatus::Skipped,
            verify_detail: "No enabled route matched this method and path".to_string(),
            filter_status: FilterStatus::Skipped,
            filter_detail: String::new(),
            is_duplicate: false,
            is_test,
            response_status: 404,
            total_latency_ms: started.elapsed().as_millis() as u64,
            deliveries: Vec::new(),
            dead_letter: false,
        };
        store.push(rec.clone());
        if let Some(cb) = on_event {
            cb();
        }
        return (404, "{\"error\":\"No matching Latch route\"}".to_string(), rec);
    };

    let now_unix = chrono::Utc::now().timestamp();
    let secret = project.resolve_secret(&route.verify.secret_name);
    let verify_res = verify_request(
        &route.verify,
        secret.as_deref(),
        &headers,
        raw_bytes,
        now_unix,
    );

    if verify_res.status == VerifyStatus::Failed {
        let rec = EventRecord {
            id: event_id,
            received_at: chrono::Utc::now().to_rfc3339(),
            method: method.to_string(),
            path: path.to_string(),
            route_id: Some(route.id.clone()),
            route_name: route.name.clone(),
            headers,
            raw_body,
            transformed_body: None,
            verify_status: verify_res.status,
            verify_detail: verify_res.detail.clone(),
            filter_status: FilterStatus::Skipped,
            filter_detail: "Stopped at signature check".to_string(),
            is_duplicate: false,
            is_test,
            response_status: 401,
            total_latency_ms: started.elapsed().as_millis() as u64,
            deliveries: Vec::new(),
            dead_letter: false,
        };
        store.push(rec.clone());
        if let Some(cb) = on_event {
            cb();
        }
        let body = serde_json::json!({ "error": verify_res.detail }).to_string();
        return (401, body, rec);
    }

    // Idempotency check (after valid signature so unauthenticated requests cannot poison cache)
    let mut is_duplicate = false;
    if let Some(idem_val) = header_ci(&headers, &route.verify.idempotency_header)
        && !idem_val.trim().is_empty()
    {
        let key = format!("{}:{}", route.id, idem_val.trim());
        let mut guard = seen_ids.lock().expect("seen_ids lock poisoned");
        if !guard.insert(key) {
            is_duplicate = true;
        }
    }

    if is_duplicate {
        let rec = EventRecord {
            id: event_id,
            received_at: chrono::Utc::now().to_rfc3339(),
            method: method.to_string(),
            path: path.to_string(),
            route_id: Some(route.id.clone()),
            route_name: route.name.clone(),
            headers,
            raw_body,
            transformed_body: None,
            verify_status: verify_res.status,
            verify_detail: verify_res.detail,
            filter_status: FilterStatus::Skipped,
            filter_detail: "Duplicate event ID ignored idempotently".to_string(),
            is_duplicate: true,
            is_test,
            response_status: 200,
            total_latency_ms: started.elapsed().as_millis() as u64,
            deliveries: Vec::new(),
            dead_letter: false,
        };
        store.push(rec.clone());
        if let Some(cb) = on_event {
            cb();
        }
        return (200, "{\"ok\":true,\"duplicate\":true}".to_string(), rec);
    }

    let parsed_json = serde_json::from_str::<serde_json::Value>(&raw_body)
        .unwrap_or_else(|_| serde_json::json!({}));
    let filter_res = evaluate_filter(&route.filter, &parsed_json);
    if filter_res.status == FilterStatus::Rejected {
        let rec = EventRecord {
            id: event_id,
            received_at: chrono::Utc::now().to_rfc3339(),
            method: method.to_string(),
            path: path.to_string(),
            route_id: Some(route.id.clone()),
            route_name: route.name.clone(),
            headers,
            raw_body,
            transformed_body: None,
            verify_status: verify_res.status,
            verify_detail: verify_res.detail,
            filter_status: filter_res.status,
            filter_detail: filter_res.detail,
            is_duplicate: false,
            is_test,
            response_status: 202,
            total_latency_ms: started.elapsed().as_millis() as u64,
            deliveries: Vec::new(),
            dead_letter: false,
        };
        store.push(rec.clone());
        if let Some(cb) = on_event {
            cb();
        }
        return (202, "{\"ok\":true,\"filtered\":true}".to_string(), rec);
    }

    let transformed_body = match apply_transform(&route.transform, &raw_body, &headers) {
        Ok(out) => out,
        Err(err) => {
            let rec = EventRecord {
                id: event_id,
                received_at: chrono::Utc::now().to_rfc3339(),
                method: method.to_string(),
                path: path.to_string(),
                route_id: Some(route.id.clone()),
                route_name: route.name.clone(),
                headers,
                raw_body,
                transformed_body: None,
                verify_status: verify_res.status,
                verify_detail: verify_res.detail,
                filter_status: filter_res.status,
                filter_detail: format!("Transform error: {err}"),
                is_duplicate: false,
                is_test,
                response_status: 422,
                total_latency_ms: started.elapsed().as_millis() as u64,
                deliveries: Vec::new(),
                dead_letter: true,
            };
            store.push(rec.clone());
            if let Some(cb) = on_event {
                cb();
            }
            let body = serde_json::json!({ "error": err }).to_string();
            return (422, body, rec);
        }
    };

    let mut deliveries = Vec::new();
    for dest in &route.destinations {
        if !dest.enabled || dest.url.trim().is_empty() {
            continue;
        }
        deliveries.push(deliver_with_retries(
            project,
            dest,
            &transformed_body,
            &event_id,
        ));
    }

    let dead_letter = deliveries.iter().any(|d| !d.success);
    let rec = EventRecord {
        id: event_id,
        received_at: chrono::Utc::now().to_rfc3339(),
        method: method.to_string(),
        path: path.to_string(),
        route_id: Some(route.id.clone()),
        route_name: route.name.clone(),
        headers,
        raw_body,
        transformed_body: Some(transformed_body),
        verify_status: verify_res.status,
        verify_detail: verify_res.detail,
        filter_status: filter_res.status,
        filter_detail: filter_res.detail,
        is_duplicate: false,
        is_test,
        response_status: 200,
        total_latency_ms: started.elapsed().as_millis() as u64,
        deliveries,
        dead_letter,
    };

    store.push(rec.clone());
    if let Some(cb) = on_event {
        cb();
    }
    (200, "{\"ok\":true}".to_string(), rec)
}

fn deliver_with_retries(
    project: &RelayProject,
    dest: &Destination,
    body: &str,
    event_id: &str,
) -> DeliveryRecord {
    let started = Instant::now();
    let max_attempts = dest.retry.max_attempts.max(1);
    let timeout = Duration::from_millis(dest.timeout_ms.max(250));
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build()
        .into();

    let mut last_status: Option<u16> = None;
    let mut last_preview = String::new();
    let mut last_error: Option<String> = None;
    let mut attempts = 0;

    for attempt in 1..=max_attempts {
        attempts = attempt;
        let mut req_headers: Vec<(String, String)> = vec![
            ("content-type".to_string(), "application/json".to_string()),
            ("x-latch-event-id".to_string(), event_id.to_string()),
            ("x-latch-attempt".to_string(), attempt.to_string()),
        ];
        for h in &dest.headers {
            if !h.name.trim().is_empty() {
                req_headers.push((h.name.trim().to_string(), h.value.clone()));
            }
        }
        if dest.outbound_sign.enabled
            && dest.outbound_sign.scheme != SignatureScheme::None
            && let Some(sec) = project.resolve_secret(&dest.outbound_sign.secret_name)
        {
            let signed = sign_headers(
                dest.outbound_sign.scheme,
                &dest.outbound_sign.header,
                &dest.outbound_sign.prefix,
                &sec,
                body.as_bytes(),
                chrono::Utc::now().timestamp(),
                event_id,
            );
            req_headers.extend(signed);
        }

        match send_once(&agent, &dest.method, &dest.url, &req_headers, body) {
            Ok((code, preview)) => {
                last_status = Some(code);
                last_preview = preview;
                if (200..300).contains(&code) {
                    return DeliveryRecord {
                        destination_id: dest.id.clone(),
                        destination_name: dest.name.clone(),
                        url: dest.url.clone(),
                        attempts,
                        status_code: Some(code),
                        success: true,
                        latency_ms: started.elapsed().as_millis() as u64,
                        response_preview: last_preview,
                        error: None,
                    };
                }
                last_error = Some(format!("Destination returned HTTP {code}"));
            }
            Err(err) => {
                last_error = Some(err);
            }
        }

        if attempt < max_attempts {
            let exp = 1u64.checked_shl(attempt - 1).unwrap_or(16);
            let wait_ms = dest
                .retry
                .initial_backoff_ms
                .saturating_mul(exp)
                .min(dest.retry.max_backoff_ms.max(50));
            std::thread::sleep(Duration::from_millis(wait_ms));
        }
    }

    DeliveryRecord {
        destination_id: dest.id.clone(),
        destination_name: dest.name.clone(),
        url: dest.url.clone(),
        attempts,
        status_code: last_status,
        success: false,
        latency_ms: started.elapsed().as_millis() as u64,
        response_preview: last_preview,
        error: last_error,
    }
}

fn send_once(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: &str,
) -> Result<(u16, String), String> {
    let bytes = body.as_bytes();
    let resp = match method.to_ascii_uppercase().as_str() {
        "PUT" => {
            let mut r = agent.put(url);
            for (k, v) in headers {
                r = r.header(k, v);
            }
            r.send(bytes)
        }
        "PATCH" => {
            let mut r = agent.patch(url);
            for (k, v) in headers {
                r = r.header(k, v);
            }
            r.send(bytes)
        }
        _ => {
            let mut r = agent.post(url);
            for (k, v) in headers {
                r = r.header(k, v);
            }
            r.send(bytes)
        }
    };
    match resp {
        Ok(mut r) => {
            let code = r.status().as_u16();
            let text = r.body_mut().read_to_string().unwrap_or_default();
            let preview: String = text.chars().take(400).collect();
            Ok((code, preview))
        }
        Err(ureq::Error::StatusCode(code)) => Ok((code, String::new())),
        Err(e) => Err(e.to_string()),
    }
}

/// Builds test headers for `route` (honoring chaos options) and dispatches either over HTTP
/// to the live local relay (`base_url_opt = Some(...)`) or in-process (`None`).
pub fn dispatch_test_request(
    base_url_opt: Option<&str>,
    project: &RelayProject,
    route: &Route,
    payload: &str,
    chaos: ChaosOptions,
    store: &EventStore,
    seen_ids: &Arc<Mutex<HashSet<String>>>,
) -> Result<EventRecord, String> {
    let event_id = format!("evt_test_{}", uuid::Uuid::new_v4());
    let now = chrono::Utc::now().timestamp();
    let ts = if chaos.expire_timestamp {
        now - (route.verify.tolerance_secs.max(60) as i64 + 3600)
    } else {
        now
    };

    let secret = project
        .resolve_secret(&route.verify.secret_name)
        .unwrap_or_default();
    let sign_body = if chaos.tamper_signature {
        format!("{payload}__tampered__")
    } else {
        payload.to_string()
    };

    let mut hdr_pairs = sign_headers(
        route.verify.scheme,
        &route.verify.header,
        &route.verify.prefix,
        &secret,
        sign_body.as_bytes(),
        ts,
        &event_id,
    );
    hdr_pairs.push(("content-type".to_string(), "application/json".to_string()));
    if !route.verify.idempotency_header.trim().is_empty()
        && !hdr_pairs
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case(&route.verify.idempotency_header))
    {
        hdr_pairs.push((route.verify.idempotency_header.clone(), event_id.clone()));
    }

    let method = route
        .methods
        .first()
        .map(String::as_str)
        .unwrap_or("POST");

    if let Some(base_url) = base_url_opt {
        let target = format!("{base_url}{}", route.path);
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .http_status_as_error(false)
            .build()
            .into();
        let started = Instant::now();
        let before_len = store.len();
        let (code, preview) = send_once(&agent, method, &target, &hdr_pairs, payload)?;
        let (final_code, _final_preview) = if chaos.send_duplicate {
            send_once(&agent, method, &target, &hdr_pairs, payload)?
        } else {
            (code, preview.clone())
        };
        if store.len() > before_len
            && let Some(latest) = store.list().first()
        {
            return Ok(latest.clone());
        }
        // External listener case (e.g. `latch-relay test`): synthesize a record from the HTTP response.
        let mut headers = BTreeMap::new();
        for (k, v) in hdr_pairs {
            headers.insert(k.to_ascii_lowercase(), v);
        }
        return Ok(EventRecord {
            id: event_id,
            received_at: chrono::Utc::now().to_rfc3339(),
            method: method.to_string(),
            path: route.path.clone(),
            route_id: Some(route.id.clone()),
            route_name: route.name.clone(),
            headers,
            raw_body: payload.to_string(),
            transformed_body: None,
            verify_status: if (200..300).contains(&final_code) {
                VerifyStatus::Valid
            } else {
                VerifyStatus::Failed
            },
            verify_detail: format!("HTTP {final_code}: {preview}"),
            filter_status: FilterStatus::Skipped,
            filter_detail: String::new(),
            is_duplicate: chaos.send_duplicate,
            is_test: true,
            response_status: final_code,
            total_latency_ms: started.elapsed().as_millis() as u64,
            deliveries: Vec::new(),
            dead_letter: !(200..300).contains(&final_code),
        });
    }

    let mut headers = BTreeMap::new();
    for (k, v) in hdr_pairs {
        headers.insert(k.to_ascii_lowercase(), v);
    }
    let (_, _, first) = process_incoming(
        project,
        store,
        seen_ids,
        method,
        &route.path,
        headers.clone(),
        payload.as_bytes(),
        true,
        None,
    );
    if chaos.send_duplicate {
        let (_, _, second) = process_incoming(
            project,
            store,
            seen_ids,
            method,
            &route.path,
            headers,
            payload.as_bytes(),
            true,
            None,
        );
        return Ok(second);
    }
    Ok(first)
}

/// Replays a captured `EventRecord` with an edited payload, optionally re-signing it.
pub fn replay_event(
    base_url_opt: Option<&str>,
    project: &RelayProject,
    original: &EventRecord,
    edited_payload: &str,
    auto_resign: bool,
    store: &EventStore,
    seen_ids: &Arc<Mutex<HashSet<String>>>,
) -> Result<EventRecord, String> {
    let route_opt = original
        .route_id
        .as_deref()
        .and_then(|rid| project.routes.iter().find(|r| r.id == rid))
        .or_else(|| project.routes.iter().find(|r| r.path == original.path));

    let mut headers = original.headers.clone();
    let new_event_id = format!("evt_replay_{}", uuid::Uuid::new_v4());

    if auto_resign && let Some(route) = route_opt {
        let secret = project
            .resolve_secret(&route.verify.secret_name)
            .unwrap_or_default();
        let signed = sign_headers(
            route.verify.scheme,
            &route.verify.header,
            &route.verify.prefix,
            &secret,
            edited_payload.as_bytes(),
            chrono::Utc::now().timestamp(),
            &new_event_id,
        );
        for (k, v) in signed {
            headers.insert(k.to_ascii_lowercase(), v);
        }
        if !route.verify.idempotency_header.trim().is_empty()
            && route.verify.scheme != SignatureScheme::StandardWebhooks
        {
            headers.insert(
                route.verify.idempotency_header.to_ascii_lowercase(),
                new_event_id,
            );
        }
    }

    if let Some(base_url) = base_url_opt {
        let target = format!("{base_url}{}", original.path);
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .http_status_as_error(false)
            .build()
            .into();
        let hdrs: Vec<(String, String)> = headers
            .iter()
            .filter(|(k, _)| !k.eq_ignore_ascii_case("content-length") && !k.eq_ignore_ascii_case("host"))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        send_once(&agent, &original.method, &target, &hdrs, edited_payload)?;
        return store
            .list()
            .into_iter()
            .next()
            .ok_or_else(|| "Replay sent, but no event was recorded".to_string());
    }

    let (_, _, rec) = process_incoming(
        project,
        store,
        seen_ids,
        &original.method,
        &original.path,
        headers,
        edited_payload.as_bytes(),
        true,
        None,
    );
    Ok(rec)
}
