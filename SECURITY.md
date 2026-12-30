# Security Policy

## Security Architecture

JZ Terminal handles financial market feeds, broker APIs, and local credentials, and is designed around defense-in-depth boundaries:

- **Authentication**: WebAuthn / passkey verification (`crates/web/src/webauthn.rs`) bound to an explicit relying-party origin.
- **Paper vs. live isolation**: Strict separation between paper and live broker gateways, per-strategy order limits, and explicit user-only live switches.
- **Tamper-evident state**: SQLite store rows and mode settings are cryptographically sealed (`crates/store`).
- **SSRF & egress controls**: Private/tailnet/link-local host blocking in vendor/news fetchers (`crates/web/src/vendors.rs`) and the MCP sidecar gate (`sidecar/schwab-mcp/gate.py`).
- **Secret redaction & prompt-injection fencing**: API keys and tokens are redacted from logs/chat (`crates/web/src/chat.rs`), and external news/web content is fenced as untrusted data with no order-placement tools exposed to AI assistants.

## Reporting a Vulnerability

Please report suspected vulnerabilities privately via GitHub Security Advisories on this repository rather than opening a public issue. Include details on affected crates/endpoints and reproduction steps.
