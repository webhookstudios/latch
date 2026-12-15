use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use latch_core::config::{
    Destination, FieldMapping, FilterConfig, FilterMode, FilterOp, FilterRule, OutboundSignConfig,
    RelayProject, RetryPolicy, Route, SecretDef, SignatureScheme, TransformConfig, TransformMode,
    VerifyConfig,
};
use latch_core::crypto::{sign_headers, verify_request};
use latch_core::engine::{ChaosOptions, RelayEngine, dispatch_test_request};
use latch_core::store::{EventStore, FilterStatus, VerifyStatus};
use latch_core::transform::{apply_transform, evaluate_filter};
use latch_core::verify::run_contract_checks;

#[test]
fn crypto_roundtrip_all_schemes_and_rejections() {
    let body = br#"{"event":"order.paid","amount":42}"#;
    let now = 1_765_000_000i64;
    let event_id = "evt_abc123";

    for (scheme, secret) in [
        (SignatureScheme::HmacSha256Hex, "my_secret_hex"),
        (SignatureScheme::TimestampedHmac, "my_secret_ts"),
        (
            SignatureScheme::StandardWebhooks,
            "whsec_bGF0Y2gtZGV2LXNlY3JldC1rZXktMzItYnl0ZXM=",
        ),
        (SignatureScheme::BearerToken, "tok_live_987"),
    ] {
        let hdr_list = sign_headers(
            scheme,
            scheme.default_header(),
            scheme.default_prefix(),
            secret,
            body,
            now,
            event_id,
        );
        let mut headers = BTreeMap::new();
        for (k, v) in hdr_list {
            headers.insert(k.to_ascii_lowercase(), v);
        }

        let cfg = VerifyConfig {
            scheme,
            header: scheme.default_header().to_string(),
            prefix: scheme.default_prefix().to_string(),
            secret_name: "sec".to_string(),
            tolerance_secs: 300,
            idempotency_header: "webhook-id".to_string(),
        };

        let ok = verify_request(&cfg, Some(secret), &headers, body, now);
        assert_eq!(ok.status, VerifyStatus::Valid, "scheme={scheme:?}: {}", ok.detail);

        let tampered = if scheme == SignatureScheme::BearerToken {
            let mut bad_headers = headers.clone();
            bad_headers.insert("authorization".to_string(), "Bearer wrong_token".to_string());
            verify_request(&cfg, Some(secret), &bad_headers, body, now)
        } else {
            verify_request(&cfg, Some(secret), &headers, br#"{"event":"tampered"}"#, now)
        };
        assert_eq!(
            tampered.status,
            VerifyStatus::Failed,
            "tampered request should fail for {scheme:?}"
        );

        if scheme.uses_timestamp() {
            let expired = verify_request(&cfg, Some(secret), &headers, body, now + 600);
            assert_eq!(
                expired.status,
                VerifyStatus::Failed,
                "expired timestamp should fail for {scheme:?}"
            );
        }
    }
}

#[test]
fn filter_and_transform_pipelines() {
    let body_str = r#"{"event":"order.paid","total":150,"customer":{"name":"Kaleb","email":"k@example.org"}}"#;
    let body_val: serde_json::Value = serde_json::from_str(body_str).unwrap();

    let filter = FilterConfig {
        enabled: true,
        mode: FilterMode::All,
        rules: vec![
            FilterRule {
                path: "event".to_string(),
                op: FilterOp::Equals,
                value: "order.paid".to_string(),
            },
            FilterRule {
                path: "total".to_string(),
                op: FilterOp::GreaterThan,
                value: "100".to_string(),
            },
            FilterRule {
                path: "customer.email".to_string(),
                op: FilterOp::Contains,
                value: "@example.org".to_string(),
            },
        ],
    };
    assert_eq!(evaluate_filter(&filter, &body_val).status, FilterStatus::Matched);

    let mut headers = BTreeMap::new();
    headers.insert("x-source".to_string(), "storefront".to_string());

    let map_cfg = TransformConfig {
        mode: TransformMode::FieldMap,
        mappings: vec![
            FieldMapping {
                key: "total".to_string(),
                template: "{{body.total}}".to_string(),
            },
            FieldMapping {
                key: "summary".to_string(),
                template: "Order for {{body.customer.name}} via {{header.x-source}}".to_string(),
            },
        ],
        template_json: String::new(),
    };
    let mapped = apply_transform(&map_cfg, body_str, &headers).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&mapped).unwrap();
    assert_eq!(parsed["total"], 150);
    assert_eq!(parsed["summary"], "Order for Kaleb via storefront");

    let tmpl_cfg = TransformConfig {
        mode: TransformMode::JsonTemplate,
        mappings: vec![],
        template_json: r#"{"who": "{{body.customer.name}}", "total": {{body.total}}}"#.to_string(),
    };
    let rendered = apply_transform(&tmpl_cfg, body_str, &headers).unwrap();
    let parsed2: serde_json::Value = serde_json::from_str(&rendered).unwrap();
    assert_eq!(parsed2["who"], "Kaleb");
    assert_eq!(parsed2["total"], 150);
}

#[test]
fn live_relay_retry_transform_idempotency_and_contract_verifier() {
    // Spawn a mock downstream HTTP receiver on port 0 that fails once with 500, then succeeds,
    // and records all delivered bodies.
    let delivered_bodies: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let hit_counter = Arc::new(AtomicUsize::new(0));
    let (mock_addr_tx, mock_addr_rx) = std::sync::mpsc::channel();
    let (mock_stop_tx, mut mock_stop_rx) = oneshot::channel::<()>();

    let bodies_clone = Arc::clone(&delivered_bodies);
    let hits_clone = Arc::clone(&hit_counter);
    let mock_thread = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            mock_addr_tx.send(listener.local_addr().unwrap()).unwrap();
            loop {
                tokio::select! {
                    _ = &mut mock_stop_rx => break,
                    res = listener.accept() => {
                        let Ok((stream, _)) = res else { continue; };
                        let io = TokioIo::new(stream);
                        let b_arc = Arc::clone(&bodies_clone);
                        let h_arc = Arc::clone(&hits_clone);
                        tokio::spawn(async move {
                            let svc = service_fn(move |req: Request<Incoming>| {
                                let b = Arc::clone(&b_arc);
                                let h = Arc::clone(&h_arc);
                                async move {
                                    let bytes = req.into_body().collect().await.unwrap().to_bytes();
                                    let n = h.fetch_add(1, Ordering::SeqCst);
                                    if n == 0 {
                                        return Ok::<_, Infallible>(
                                            Response::builder()
                                                .status(StatusCode::INTERNAL_SERVER_ERROR)
                                                .body(Full::new(Bytes::from_static(b"transient")))
                                                .unwrap(),
                                        );
                                    }
                                    b.lock().unwrap().push(String::from_utf8_lossy(&bytes).into_owned());
                                    Ok::<_, Infallible>(
                                        Response::builder()
                                            .status(StatusCode::OK)
                                            .body(Full::new(Bytes::from_static(b"accepted")))
                                            .unwrap(),
                                    )
                                }
                            });
                            let _ = http1::Builder::new().serve_connection(io, svc).await;
                        });
                    }
                }
            }
        });
    });

    let mock_addr = mock_addr_rx.recv().unwrap();
    let mock_url = format!("http://{mock_addr}/receive");

    let project = RelayProject {
        name: "Test relay".to_string(),
        description: "Integration test".to_string(),
        listen_host: "127.0.0.1".to_string(),
        listen_port: 0,
        secrets: vec![SecretDef {
            name: "in_sec".to_string(),
            env_var: "LATCH_TEST_IN_SEC".to_string(),
            local_value: "whsec_bGF0Y2gtZGV2LXNlY3JldC1rZXktMzItYnl0ZXM=".to_string(),
        }],
        routes: vec![Route {
            id: "r1".to_string(),
            name: "Orders".to_string(),
            enabled: true,
            path: "/hooks/orders".to_string(),
            methods: vec!["POST".to_string()],
            sample_payload: r#"{"event":"order.paid","id":"ord_77"}"#.to_string(),
            verify: VerifyConfig {
                scheme: SignatureScheme::StandardWebhooks,
                header: "webhook-signature".to_string(),
                prefix: String::new(),
                secret_name: "in_sec".to_string(),
                tolerance_secs: 300,
                idempotency_header: "webhook-id".to_string(),
            },
            filter: FilterConfig::default(),
            transform: TransformConfig {
                mode: TransformMode::FieldMap,
                mappings: vec![FieldMapping {
                    key: "order".to_string(),
                    template: "{{body.id}}".to_string(),
                }],
                template_json: String::new(),
            },
            destinations: vec![Destination {
                id: "d1".to_string(),
                name: "Mock downstream".to_string(),
                enabled: true,
                url: mock_url,
                method: "POST".to_string(),
                headers: vec![],
                timeout_ms: 3000,
                outbound_sign: OutboundSignConfig::default(),
                retry: RetryPolicy {
                    max_attempts: 3,
                    initial_backoff_ms: 30,
                    max_backoff_ms: 100,
                },
            }],
        }],
    };

    let shared_proj = Arc::new(RwLock::new(project.clone()));
    let store = EventStore::in_memory();
    let engine = RelayEngine::start(shared_proj, store.clone(), None).unwrap();
    let base_url = engine.base_url();

    // 1. Dispatch valid signed webhook + duplicate chaos -> first retries from 500 to 200,
    // second is deduplicated without re-delivering!
    let route = &project.routes[0];
    let rec = dispatch_test_request(
        Some(&base_url),
        &project,
        route,
        &route.sample_payload,
        ChaosOptions {
            tamper_signature: false,
            expire_timestamp: false,
            send_duplicate: true,
        },
        &store,
        &engine.seen_ids(),
    )
    .unwrap();
    assert!(rec.is_duplicate, "second event should be marked duplicate");

    let all_events = store.list();
    assert_eq!(all_events.len(), 2);
    let first_event = &all_events[1];
    assert_eq!(first_event.verify_status, VerifyStatus::Valid);
    assert_eq!(first_event.deliveries.len(), 1);
    assert!(first_event.deliveries[0].success);
    assert_eq!(first_event.deliveries[0].attempts, 2);

    let delivered = delivered_bodies.lock().unwrap();
    assert_eq!(delivered.len(), 1);
    let delivered_json: serde_json::Value = serde_json::from_str(&delivered[0]).unwrap();
    assert_eq!(delivered_json["order"], "ord_77");
    drop(delivered);

    // 2. Tampered request fails verification with 401
    let tampered = dispatch_test_request(
        Some(&base_url),
        &project,
        route,
        &route.sample_payload,
        ChaosOptions {
            tamper_signature: true,
            expire_timestamp: false,
            send_duplicate: false,
        },
        &store,
        &engine.seen_ids(),
    )
    .unwrap();
    assert_eq!(tampered.verify_status, VerifyStatus::Failed);
    assert_eq!(tampered.response_status, 401);

    // 3. Contract verifier against the running RelayEngine passes all 4 checks
    let target = format!("{base_url}{}", route.path);
    let checks = run_contract_checks(&project, route, &target);
    assert_eq!(checks.len(), 4);
    for chk in &checks {
        assert!(chk.passed, "check '{}' failed: {}", chk.name, chk.actual);
    }

    engine.stop();
    let _ = mock_stop_tx.send(());
    let _ = mock_thread.join();
}
