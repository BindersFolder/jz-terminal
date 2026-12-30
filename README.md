# JZ Terminal

A self-hosted trading terminal, market scanner, and order management platform built with a multi-crate Rust backend and a TypeScript web frontend.

## Architecture

- **Rust workspace (`crates/`)**:
  - `station` / `engine` / `daytrade` / `hod-core` — Live market scanners, intraday execution rules, and paper/live strategy orchestration
  - `web` — HTTP/WebSocket API, WebAuthn passkey authentication, session management, SSRF/host filtering, and secret redaction
  - `store` — SQLite persistence with tamper-evident cryptographic sealing
  - `broker`, `alpaca`, `schwab`, `webull`, `moomoo`, `moomoo_trade`, `moomoo_relay`, `kalshi`, `ninjatrader` — Broker and market-data adapters with strict paper/live separation
  - `news`, `alerts`, `claude`, `mcp_client` — News ingestion, alerting, and sandboxed read-only AI assistant integration
  - `qtmath`, `jzhistory`, `backtest`, `strategies` — Quantitative indicators, historical pack reading, and backtesting
- **Web frontend (`screen/`)**: TypeScript single-page interface for multi-chart day trading, scanners, order tickets, passkey management, and account monitoring.
- **Sidecar (`sidecar/schwab-mcp/`)**: Locked-down MCP sidecar with an HTTP security gate (`gate.py`) blocking private/internal IP ranges and enforcing strict request policies.
- **Gateway (`gateway/`)**: Containerized broker gateway templates and systemd unit examples.

## Configuration

Copy `.env.example` to `.env` and supply your own credentials and `STATION_HTTPS_ADDRESS` (defaults to `https://terminal.example.ts.net` as a placeholder). Never commit `.env` files, broker keys, or `data/seal.key`.

## License

Released under the [MIT License](LICENSE).
