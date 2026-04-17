# core/

Rust realtime/API core for Mezaam. One workspace, multiple crates — all high-concurrency, latency-critical work lives here.

## Planned crates (populated milestone-by-milestone)

| Crate | Purpose | Milestone |
|---|---|---|
| `gateway` | Axum HTTP/WSS/WebRTC entry, auth, rate-limit | M0/M1 |
| `router` | **Only place** LLM SDKs are imported. L0–L6 routing. | M1 |
| `cache` | L1 (Redis) + L2/L3 (pgvector) + L4 templates | M1/M2 |
| `memory` | pgvector + Apache AGE adapters, memory_version | M2 |
| `companion` | RAG + tool-use prompt orchestration | M2 |
| `outreach` | WhatsApp Cloud API client + consent/template gate | M4 |
| `proto` | Shared schemas (protobuf) | M1 |

## Rules (from `.windsurf/rules/mezaam.md`)

- No `unsafe` code (forbidden at workspace level).
- LLM SDKs imported **only** inside `router/`.
- Outbound messaging HTTP **only** inside `outreach/`.
- All response paths go through the router's cache ladder.

## Local dev

Each crate will ship its own README when it comes online. Until then, CI lints/tests the empty workspace.
