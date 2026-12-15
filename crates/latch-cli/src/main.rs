//! `latch-relay` — headless webhook relay runner, test emitter, and contract verifier.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

use clap::{Parser, Subcommand};
use latch_core::config::RelayProject;
use latch_core::engine::{ChaosOptions, RelayEngine, dispatch_test_request};
use latch_core::store::EventStore;
use latch_core::templates::build_template;
use latch_core::verify::run_contract_checks;

#[derive(Parser)]
#[command(
    name = "latch-relay",
    version = latch_core::VERSION,
    about = "Run, test, and verify Latch webhook pipelines from the terminal"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Start the headless webhook relay server from a relay.toml config
    Run {
        /// Path to the relay.toml configuration file
        config: PathBuf,
        /// Override listen host (e.g. 0.0.0.0)
        #[arg(long)]
        host: Option<String>,
        /// Override listen port
        #[arg(long)]
        port: Option<u16>,
        /// Append captured events as JSON lines to this file
        #[arg(long)]
        log: Option<PathBuf>,
    },
    /// Sign and send a test webhook against a route or target URL
    Test {
        /// Path to the relay.toml configuration file
        config: PathBuf,
        /// Route path to test (e.g. /hooks/orders)
        #[arg(long)]
        route: String,
        /// Optional target base URL (defaults to http://<host>:<port> from config)
        #[arg(long)]
        target: Option<String>,
        /// Optional JSON payload file (defaults to route sample_payload)
        #[arg(long)]
        payload: Option<PathBuf>,
        /// Corrupt the signature to verify rejection
        #[arg(long)]
        tamper: bool,
        /// Use an expired timestamp
        #[arg(long)]
        expired: bool,
        /// Send the same event ID twice
        #[arg(long)]
        duplicate: bool,
    },
    /// Run automated security, latency, and idempotency checks against a live receiver
    Verify {
        /// Path to the relay.toml configuration file
        config: PathBuf,
        /// Route path in config whose signing settings and sample payload are used
        #[arg(long)]
        route: String,
        /// Full URL of the receiver endpoint to verify
        #[arg(long)]
        target: String,
    },
    /// Create a starter relay.toml file from a template
    Init {
        /// Template ID: catch-inspect, verify-forward, reshape-fanout, signed-studio
        #[arg(long, default_value = "verify-forward")]
        template: String,
        /// Output file path
        #[arg(short, long, default_value = "relay.toml")]
        output: PathBuf,
    },
}

fn main() {
    let cli = Cli::parse();
    let code = match cli.command {
        Command::Run {
            config,
            host,
            port,
            log,
        } => cmd_run(config, host, port, log),
        Command::Test {
            config,
            route,
            target,
            payload,
            tamper,
            expired,
            duplicate,
        } => cmd_test(config, route, target, payload, tamper, expired, duplicate),
        Command::Verify {
            config,
            route,
            target,
        } => cmd_verify(config, route, target),
        Command::Init { template, output } => cmd_init(template, output),
    };
    std::process::exit(code);
}

fn cmd_run(config: PathBuf, host: Option<String>, port: Option<u16>, log: Option<PathBuf>) -> i32 {
    let mut project = match RelayProject::load_toml(&config) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    if let Some(h) = host {
        project.listen_host = h;
    }
    if let Some(p) = port {
        project.listen_port = p;
    }

    let store = match log {
        Some(path) => EventStore::with_file(path),
        None => EventStore::in_memory(),
    };

    let store_cb = store.clone();
    let cb = Arc::new(move || {
        if let Some(ev) = store_cb.list().first() {
            let deliv_summary = if ev.deliveries.is_empty() {
                "no destinations".to_string()
            } else {
                ev.deliveries
                    .iter()
                    .map(|d| {
                        let st = d
                            .status_code
                            .map(|c| c.to_string())
                            .unwrap_or_else(|| "err".to_string());
                        format!("{}={} ({}x)", d.destination_name, st, d.attempts)
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            println!(
                "[{}] {} {} -> HTTP {} | {} | {} | {} ms",
                ev.received_at,
                ev.method,
                ev.path,
                ev.response_status,
                ev.verify_status.label(),
                deliv_summary,
                ev.total_latency_ms
            );
        }
    });

    let shared = Arc::new(RwLock::new(project.clone()));
    let engine = match RelayEngine::start(shared, store, Some(cb)) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };

    println!(
        "Latch relay listening on {} ({} route(s))",
        engine.base_url(),
        project.routes.iter().filter(|r| r.enabled).count()
    );
    for r in &project.routes {
        if r.enabled {
            println!("  {} -> {} ({})", r.path, r.name, r.verify.scheme.short_label());
        }
    }
    println!("Press Ctrl+C to stop.");

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    rt.block_on(async {
        let _ = tokio::signal::ctrl_c().await;
    });
    engine.stop();
    0
}

fn cmd_test(
    config: PathBuf,
    route_path: String,
    target: Option<String>,
    payload_file: Option<PathBuf>,
    tamper: bool,
    expired: bool,
    duplicate: bool,
) -> i32 {
    let project = match RelayProject::load_toml(&config) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let norm = if route_path.starts_with('/') {
        route_path
    } else {
        format!("/{route_path}")
    };
    let Some(route) = project.routes.iter().find(|r| r.path == norm) else {
        eprintln!("error: no route found with path '{norm}'");
        return 1;
    };
    let payload = match payload_file {
        Some(p) => match std::fs::read_to_string(&p) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("error: could not read {}: {e}", p.display());
                return 1;
            }
        },
        None => route.sample_payload.clone(),
    };
    let base_url = target.unwrap_or_else(|| format!("http://{}:{}", project.listen_host, project.listen_port));
    let store = EventStore::in_memory();
    let seen = Arc::new(Mutex::new(HashSet::new()));
    match dispatch_test_request(
        Some(&base_url),
        &project,
        route,
        &payload,
        ChaosOptions {
            tamper_signature: tamper,
            expire_timestamp: expired,
            send_duplicate: duplicate,
        },
        &store,
        &seen,
    ) {
        Ok(rec) => {
            println!("HTTP {} ({} ms)", rec.response_status, rec.total_latency_ms);
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

fn cmd_verify(config: PathBuf, route_path: String, target: String) -> i32 {
    let project = match RelayProject::load_toml(&config) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let norm = if route_path.starts_with('/') {
        route_path
    } else {
        format!("/{route_path}")
    };
    let Some(route) = project.routes.iter().find(|r| r.path == norm) else {
        eprintln!("error: no route found with path '{norm}'");
        return 1;
    };

    let checks = run_contract_checks(&project, route, &target);
    let mut all_ok = true;
    for chk in &checks {
        let badge = if chk.passed { "PASS" } else { "FAIL" };
        println!("[{badge}] {} — expected {}, got {}", chk.name, chk.expected, chk.actual);
        if !chk.passed {
            all_ok = false;
        }
    }
    if all_ok { 0 } else { 1 }
}

fn cmd_init(template: String, output: PathBuf) -> i32 {
    let project = build_template(&template);
    if let Err(e) = project.save_toml(&output) {
        eprintln!("error: {e}");
        return 1;
    }
    println!("Wrote {} (template: {template})", output.display());
    0
}
