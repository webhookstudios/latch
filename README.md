# Latch

**Build, test, and run webhooks on your own computer.**

Part of the Sedge family of apps by webhookstudios, built in Rust for Windows, Mac, and Linux. Everything runs locally on your computer.

## What Latch does

- **Visual route studio in plain TOML**: Define inbound paths, HTTP methods, verification rules, filters, transforms, retries, and fan-out destinations in portable `.toml` files with secret values stripped cleanly when sharing.
- **Five signature schemes**: Verify and sign requests with HMAC-SHA256 hex, Timestamped HMAC, Standard Webhooks, Bearer token, or unsigned mode, with constant-time checks and replay protection.
- **Filter and transform payloads**: Match incoming JSON events with field rules (`all` or `any`), map fields or render templates, and test changes side-by-side against sample payloads.
- **Live local relay & event inspector**: Listen on a local port, capture deliveries, inspect headers and JSON diffs, replay events, and simulate tampered signatures, expired timestamps, or duplicates.
- **Export & headless relay**: Generate Dockerfiles, Docker Compose files, systemd units, and starter Rust, TypeScript, and Python handlers, or run the included `latch-relay` CLI directly in production.

## Building

```sh
cargo test --workspace
cargo build --release -p latch -p latch-cli
./target/release/latch --self-check
./target/release/latch-relay --version
```

### Linux `.deb` package

```sh
./build-deb.sh
```

### macOS universal `.dmg`

```sh
./packaging/macos/build.sh
```

### Windows installer

Built via `.github/workflows/installers.yml` using `packaging/windows/latch.iss`.
