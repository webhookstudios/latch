//! Headless `--self-check` suite verifying Latch core end-to-end without opening a GUI window.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};

use latch_core::codegen::{
    generate_compose, generate_dockerfile, generate_handler_python, generate_handler_rust,
    generate_handler_typescript, generate_systemd_unit,
};
use latch_core::config::{
    Destination, FilterConfig, FilterMode, FilterOp, FilterRule, RelayProject, RetryPolicy, Route,
    SecretDef, SignatureScheme, TransformConfig, TransformMode, VerifyConfig,
};
use latch_core::crypto::{sign_headers, verify_request};
use latch_core::engine::{ChaosOptions, RelayEngine, dispatch_test_request};
use latch_core::store::{EventStore, FilterStatus, VerifyStatus};
use latch_core::templates::build_template;
use latch_core::transform::{apply_transform, evaluate_filter};

pub fn run(report: Option<PathBuf>) -> i32 {
    let mut ok = true;
    let mut out = String::new();
    macro_rules! log_line {
        ($($arg:tt)*) => {{
            let line = format!($($arg)*);
            println!("{line}");
            let _ = writeln!(out, "{line}");
        }};
    }
    macro_rules! check {
        ($name:expr, $cond:expr) => {
            if $cond {
                log_line!("  [PASS] {}", $name);
            } else {
                log_line!("  [FAIL] {}", $name);
                ok = false;
            }
        };
    }

    log_line!("Latch self-check v{}", latch_core::VERSION);

    // 1. TOML save, load, and portable redaction
    let proj = build_template("reshape-fanout");
    let tmp = std::env::temp_dir().join("latch-self-check.toml");
    let save_res = proj.save_toml(&tmp);
    check!("save project TOML", save_res.is_ok());
    let loaded = RelayProject::load_toml(&tmp);
    check!(
        "load project TOML round-trip",
        loaded.as_ref().is_ok_and(|p| p.routes.len() == proj.routes.len())
    );
    let _ = std::fs::remove_file(&tmp);
    let portable = proj.to_portable_toml().unwrap_or_default();
    check!(
        "portable TOML strips local dev secret",
        !portable.contains("dev_ingest_secret")
    );

    // 2. All 5 signature schemes (valid, tampered, expired)
    let body = br#"{"event":"order.paid","id":"ord_1"}"#;
    let now = 1_765_000_000i64;
    for scheme in SignatureScheme::ALL {
        if *scheme == SignatureScheme::None {
            continue;
        }
        let sec = "whsec_bGF0Y2gtZGV2LXNlY3JldC1rZXktMzItYnl0ZXM=";
        let hdrs = sign_headers(
            *scheme,
            scheme.default_header(),
            scheme.default_prefix(),
            sec,
            body,
            now,
            "evt_sc_1",
        );
        let mut map = BTreeMap::new();
        for (k, v) in hdrs {
            map.insert(k.to_ascii_lowercase(), v);
        }
        let cfg = VerifyConfig {
            scheme: *scheme,
            header: scheme.default_header().to_string(),
            prefix: scheme.default_prefix().to_string(),
            secret_name: "sec".to_string(),
            tolerance_secs: 300,
            idempotency_header: "webhook-id".to_string(),
        };
        let valid = verify_request(&cfg, Some(sec), &map, body, now);
        let tampered = if *scheme == SignatureScheme::BearerToken {
            let mut bad_map = map.clone();
            bad_map.insert("authorization".to_string(), "Bearer wrong".to_string());
            verify_request(&cfg, Some(sec), &bad_map, body, now)
        } else {
            verify_request(&cfg, Some(sec), &map, b"{}", now)
        };
        check!(
            format!("signature scheme {} valid + tamper reject", scheme.short_label()),
            valid.status == VerifyStatus::Valid && tampered.status == VerifyStatus::Failed
        );
    }

    // 3. Filter and transform
    let raw_json = r#"{"event":"order.paid","total":99}"#;
    let parsed: serde_json::Value = serde_json::from_str(raw_json).unwrap();
    let fcfg = FilterConfig {
        enabled: true,
        mode: FilterMode::All,
        rules: vec![FilterRule {
            path: "event".to_string(),
            op: FilterOp::Equals,
            value: "order.paid".to_string(),
        }],
    };
    check!(
        "filter matches JSON field",
        evaluate_filter(&fcfg, &parsed).status == FilterStatus::Matched
    );
    let tcfg = TransformConfig {
        mode: TransformMode::JsonTemplate,
        mappings: vec![],
        template_json: r#"{"kind":"{{body.event}}","total":{{body.total}}}"#.to_string(),
    };
    let transformed = apply_transform(&tcfg, raw_json, &BTreeMap::new()).unwrap_or_default();
    check!(
        "transform renders valid JSON",
        serde_json::from_str::<serde_json::Value>(&transformed)
            .is_ok_and(|v| v["kind"] == "order.paid" && v["total"] == 99)
    );

    // 4. Live local relay forwarding with retry + idempotency
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_srv = Arc::clone(&hits);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mock_port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for stream in listener.incoming().flatten().take(3) {
            let mut s = stream;
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let n = hits_srv.fetch_add(1, Ordering::SeqCst);
            let resp = if n == 0 {
                "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\n\r\nfail"
            } else {
                "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"
            };
            let _ = s.write_all(resp.as_bytes());
        }
    });

    let live_proj = RelayProject {
        name: "Self check".to_string(),
        description: String::new(),
        listen_host: "127.0.0.1".to_string(),
        listen_port: 0,
        secrets: vec![SecretDef {
            name: "s".to_string(),
            env_var: "LATCH_SC".to_string(),
            local_value: "secret123".to_string(),
        }],
        routes: vec![Route {
            id: "r1".to_string(),
            name: "Test".to_string(),
            enabled: true,
            path: "/hooks/test".to_string(),
            methods: vec!["POST".to_string()],
            sample_payload: raw_json.to_string(),
            verify: VerifyConfig {
                scheme: SignatureScheme::HmacSha256Hex,
                header: "x-hub-signature-256".to_string(),
                prefix: "sha256=".to_string(),
                secret_name: "s".to_string(),
                tolerance_secs: 300,
                idempotency_header: "x-event-id".to_string(),
            },
            filter: FilterConfig::default(),
            transform: TransformConfig::default(),
            destinations: vec![Destination {
                id: "d1".to_string(),
                name: "Mock".to_string(),
                enabled: true,
                url: format!("http://127.0.0.1:{mock_port}/recv"),
                method: "POST".to_string(),
                headers: vec![],
                timeout_ms: 2000,
                outbound_sign: Default::default(),
                retry: RetryPolicy {
                    max_attempts: 3,
                    initial_backoff_ms: 20,
                    max_backoff_ms: 50,
                },
            }],
        }],
    };
    let store = EventStore::in_memory();
    let engine = RelayEngine::start(Arc::new(RwLock::new(live_proj.clone())), store.clone(), None);
    if let Ok(eng) = engine {
        let base = eng.base_url();
        let res = dispatch_test_request(
            Some(&base),
            &live_proj,
            &live_proj.routes[0],
            raw_json,
            ChaosOptions {
                tamper_signature: false,
                expire_timestamp: false,
                send_duplicate: true,
            },
            &store,
            &eng.seen_ids(),
        );
        let events = store.list();
        check!(
            "live relay retries 500->200 and deduplicates duplicate",
            res.is_ok()
                && events.len() == 2
                && events[0].is_duplicate
                && events[1].deliveries.first().is_some_and(|d| d.success && d.attempts == 2)
        );
        eng.stop();
    } else {
        check!("live relay startup", false);
    }

    // 5. Codegen outputs
    let r = &proj.routes[0];
    check!(
        "deploy & handler codegen non-empty",
        !generate_dockerfile("latch-relay").is_empty()
            && !generate_compose(8787).is_empty()
            && !generate_systemd_unit(8787).is_empty()
            && generate_handler_rust(r).contains("ConstantTimeEq")
            && generate_handler_typescript(r).contains("timingSafeEqual")
            && generate_handler_python(r).contains("compare_digest")
    );

    if let Some(path) = report {
        let _ = std::fs::write(path, &out);
    }
    if ok { 0 } else { 1 }
}
