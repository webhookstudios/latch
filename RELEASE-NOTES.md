## Latch 0.1.0

First release of Latch for Windows, Mac, and Linux (including the `latch-relay` CLI):

- Visual webhook route studio backed by portable `.toml` project files with automatic secret redaction for team sharing.
- Five signature verification and signing schemes: HMAC-SHA256 hex, Timestamped HMAC, Standard Webhooks, Bearer token, and None.
- JSON event filters (`all`/`any` rules) and payload transforms (field mapping and JSON template rendering).
- Built-in local webhook listener with live event log, header and payload diff inspector, one-click replay, and chaos testing (tamper signature, expire timestamp, send duplicate).
- Export ready-to-deploy Dockerfiles, Docker Compose configs, systemd units, and constant-time starter handlers for Rust, TypeScript, and Python.
- Headless `latch-relay` CLI included in every package (`run`, `test`, `verify`, `init`).
- Full Sedge theme system (12 themes in light and dark, 10 accent colors, collapsible picker in settings) plus an optional AI Assistant.
