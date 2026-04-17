# 0002 — Rust core + Go workers split

- **Status:** Accepted
- **Date:** 2026-04-17

## Context

Two different workloads with different constraints:

1. **Realtime path** (STT → router/cache → LLM → TTS streaming): latency-critical, high concurrency, memory-safety matters, runs on the hot path.
2. **Batch workers** (Gmail ingest, WA export parsing, photo EXIF/scene, scheduler, embedding generation): throughput-oriented, lots of I/O, many external API SDKs, team velocity matters.

## Decision

- **Realtime core in Rust** (Axum + Tokio). One binary, `core/`, owns the gateway, router, cache, memory service, companion service, outreach service. Rust is also used inside the Flutter app via `flutter_rust_bridge`.
- **Batch workers in Go**, under `workers/`. Each worker is a small service: `workers/gmail`, `workers/wa-import`, `workers/photo`, `workers/scheduler`, `workers/embedder`, `workers/cost-aggregator`.
- Inter-service communication: gRPC internal, HTTP/WS/WebRTC external. Shared schemas in `core/proto/`.

## Consequences

### Positive
- Rust gives us the latency envelope and memory safety we need on the hot path.
- Go gives us rapid iteration, excellent SDK ecosystem, and low operational cost for workers.
- Clear boundary reduces cognitive load — realtime people work in Rust, ingest people work in Go.

### Negative / trade-offs
- Two languages to maintain and hire for.
- Duplicate utilities (logging, tracing setup) across languages.
- Cross-language schema management requires discipline (protobuf).

### Neutral
- If Rust reaches the ingest workloads cleanly, we may consolidate later — but only via ADR.

## Alternatives considered

- **Rust everywhere.** Rejected for v1: ingest worker velocity suffers; many vendor SDKs are Go/Python-first.
- **Go everywhere.** Rejected: Go GC pauses and lack of zero-cost abstractions are tangible in the realtime voice path.
- **Python workers.** Rejected: deployment footprint, cold-start, and type-safety trade-offs vs Go.

## Links

- Related docs: [`../01-architecture.md`](../01-architecture.md)
