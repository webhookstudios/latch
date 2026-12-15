//! Starter webhook relay templates (plain Sedge wording, no third-party brand names).

use crate::config::{
    Destination, FieldMapping, FilterConfig, FilterMode, FilterOp, FilterRule, HeaderPair,
    OutboundSignConfig, RelayProject, RetryPolicy, Route, SecretDef, SignatureScheme,
    TransformConfig, TransformMode, VerifyConfig,
};

pub struct Template {
    pub id: &'static str,
    pub name: &'static str,
    pub subtitle: &'static str,
}

pub const TEMPLATES: &[Template] = &[
    Template {
        id: "catch-inspect",
        name: "Catch and inspect",
        subtitle: "Open a local endpoint to capture, diff, and replay incoming webhooks.",
    },
    Template {
        id: "verify-forward",
        name: "Verify and forward",
        subtitle: "Check HMAC signatures and replay windows before forwarding to your app.",
    },
    Template {
        id: "reshape-fanout",
        name: "Reshape and fan out",
        subtitle: "Filter events, map JSON fields, and deliver to multiple endpoints with retries.",
    },
    Template {
        id: "signed-studio",
        name: "Standard Webhooks relay",
        subtitle: "Verify inbound Standard Webhooks and re-sign outbound deliveries.",
    },
];

pub fn build_template(id: &str) -> RelayProject {
    match id {
        "verify-forward" => RelayProject {
            name: "Verified local relay".to_string(),
            description: "Checks timestamped HMAC signatures before forwarding locally.".to_string(),
            listen_host: "127.0.0.1".to_string(),
            listen_port: 8787,
            secrets: vec![SecretDef {
                name: "signing_secret".to_string(),
                env_var: "LATCH_SIGNING_SECRET".to_string(),
                local_value: "dev_secret_key_change_me".to_string(),
            }],
            routes: vec![Route {
                id: uuid::Uuid::new_v4().to_string(),
                name: "Payment updates".to_string(),
                enabled: true,
                path: "/hooks/payments".to_string(),
                methods: vec!["POST".to_string()],
                sample_payload: serde_json::to_string_pretty(&serde_json::json!({
                    "id": "evt_pay_402",
                    "event": "payment.succeeded",
                    "amount_cents": 2900,
                    "currency": "USD",
                    "customer": { "id": "cus_19", "tier": "pro" }
                }))
                .unwrap(),
                verify: VerifyConfig {
                    scheme: SignatureScheme::TimestampedHmac,
                    header: "x-webhook-signature".to_string(),
                    prefix: String::new(),
                    secret_name: "signing_secret".to_string(),
                    tolerance_secs: 300,
                    idempotency_header: "x-event-id".to_string(),
                },
                filter: FilterConfig::default(),
                transform: TransformConfig::default(),
                destinations: vec![Destination {
                    id: uuid::Uuid::new_v4().to_string(),
                    name: "App server".to_string(),
                    enabled: true,
                    url: "http://127.0.0.1:3000/api/webhooks/payments".to_string(),
                    method: "POST".to_string(),
                    headers: vec![],
                    timeout_ms: 5000,
                    outbound_sign: OutboundSignConfig::default(),
                    retry: RetryPolicy::default(),
                }],
            }],
        },
        "reshape-fanout" => RelayProject {
            name: "Order pipeline".to_string(),
            description: "Filters paid orders, shapes a clean payload, and fans out.".to_string(),
            listen_host: "127.0.0.1".to_string(),
            listen_port: 8787,
            secrets: vec![SecretDef {
                name: "ingest_secret".to_string(),
                env_var: "LATCH_INGEST_SECRET".to_string(),
                local_value: "dev_ingest_secret".to_string(),
            }],
            routes: vec![Route {
                id: uuid::Uuid::new_v4().to_string(),
                name: "Paid orders".to_string(),
                enabled: true,
                path: "/hooks/orders".to_string(),
                methods: vec!["POST".to_string()],
                sample_payload: serde_json::to_string_pretty(&serde_json::json!({
                    "id": "ord_901",
                    "event": "order.paid",
                    "total": 145.50,
                    "customer": { "name": "Sam Rivera", "email": "sam@example.org" },
                    "items": [{ "sku": "mug-teal", "qty": 2 }]
                }))
                .unwrap(),
                verify: VerifyConfig {
                    scheme: SignatureScheme::HmacSha256Hex,
                    header: "x-hub-signature-256".to_string(),
                    prefix: "sha256=".to_string(),
                    secret_name: "ingest_secret".to_string(),
                    tolerance_secs: 300,
                    idempotency_header: "x-delivery-id".to_string(),
                },
                filter: FilterConfig {
                    enabled: true,
                    mode: FilterMode::All,
                    rules: vec![FilterRule {
                        path: "event".to_string(),
                        op: FilterOp::Equals,
                        value: "order.paid".to_string(),
                    }],
                },
                transform: TransformConfig {
                    mode: TransformMode::FieldMap,
                    mappings: vec![
                        FieldMapping {
                            key: "order_id".to_string(),
                            template: "{{body.id}}".to_string(),
                        },
                        FieldMapping {
                            key: "customer_email".to_string(),
                            template: "{{body.customer.email}}".to_string(),
                        },
                        FieldMapping {
                            key: "summary".to_string(),
                            template: "Paid order {{body.id}} from {{body.customer.name}}".to_string(),
                        },
                        FieldMapping {
                            key: "processed_at".to_string(),
                            template: "{{now}}".to_string(),
                        },
                    ],
                    template_json: "{\n  \"order_id\": \"{{body.id}}\",\n  \"summary\": \"Paid order from {{body.customer.name}}\"\n}".to_string(),
                },
                destinations: vec![
                    Destination {
                        id: uuid::Uuid::new_v4().to_string(),
                        name: "Fulfillment worker".to_string(),
                        enabled: true,
                        url: "http://127.0.0.1:4000/fulfill".to_string(),
                        method: "POST".to_string(),
                        headers: vec![HeaderPair {
                            name: "x-latch-source".to_string(),
                            value: "order-pipeline".to_string(),
                        }],
                        timeout_ms: 5000,
                        outbound_sign: OutboundSignConfig::default(),
                        retry: RetryPolicy::default(),
                    },
                    Destination {
                        id: uuid::Uuid::new_v4().to_string(),
                        name: "Team notification".to_string(),
                        enabled: false,
                        url: "http://127.0.0.1:4001/notify".to_string(),
                        method: "POST".to_string(),
                        headers: vec![],
                        timeout_ms: 4000,
                        outbound_sign: OutboundSignConfig::default(),
                        retry: RetryPolicy::default(),
                    },
                ],
            }],
        },
        "signed-studio" => RelayProject {
            name: "Standard Webhooks relay".to_string(),
            description: "Validates Standard Webhooks and re-signs forwarded messages.".to_string(),
            listen_host: "127.0.0.1".to_string(),
            listen_port: 8787,
            secrets: vec![
                SecretDef {
                    name: "inbound_key".to_string(),
                    env_var: "LATCH_INBOUND_KEY".to_string(),
                    local_value: "whsec_bGF0Y2gtaW5ib3VuZC1rZXktMzItYnl0ZXM=".to_string(),
                },
                SecretDef {
                    name: "outbound_key".to_string(),
                    env_var: "LATCH_OUTBOUND_KEY".to_string(),
                    local_value: "whsec_bGF0Y2gtb3V0Ym91bmQta2V5LTMyLWJ5dGVz".to_string(),
                },
            ],
            routes: vec![Route {
                id: uuid::Uuid::new_v4().to_string(),
                name: "Account events".to_string(),
                enabled: true,
                path: "/hooks/accounts".to_string(),
                methods: vec!["POST".to_string()],
                sample_payload: serde_json::to_string_pretty(&serde_json::json!({
                    "type": "account.updated",
                    "account_id": "acc_512",
                    "plan": "studio"
                }))
                .unwrap(),
                verify: VerifyConfig {
                    scheme: SignatureScheme::StandardWebhooks,
                    header: "webhook-signature".to_string(),
                    prefix: String::new(),
                    secret_name: "inbound_key".to_string(),
                    tolerance_secs: 300,
                    idempotency_header: "webhook-id".to_string(),
                },
                filter: FilterConfig::default(),
                transform: TransformConfig::default(),
                destinations: vec![Destination {
                    id: uuid::Uuid::new_v4().to_string(),
                    name: "Downstream service".to_string(),
                    enabled: true,
                    url: "http://127.0.0.1:3000/hooks/accounts".to_string(),
                    method: "POST".to_string(),
                    headers: vec![],
                    timeout_ms: 5000,
                    outbound_sign: OutboundSignConfig {
                        enabled: true,
                        scheme: SignatureScheme::StandardWebhooks,
                        header: "webhook-signature".to_string(),
                        prefix: String::new(),
                        secret_name: "outbound_key".to_string(),
                    },
                    retry: RetryPolicy::default(),
                }],
            }],
        },
        _ => RelayProject {
            name: "Local webhook catcher".to_string(),
            description: "Captures incoming requests locally for inspection and replay.".to_string(),
            listen_host: "127.0.0.1".to_string(),
            listen_port: 8787,
            secrets: vec![SecretDef {
                name: "signing_secret".to_string(),
                env_var: "LATCH_SIGNING_SECRET".to_string(),
                local_value: "dev_secret_key".to_string(),
            }],
            routes: vec![Route::default()],
        },
    }
}
