# 0001 — Flutter as the client framework

- **Status:** Accepted
- **Date:** 2026-04-17

## Context

Mezaam is a voice-first, presence-feel mobile app targeting iOS and Android in v1. The UX depends on:
- Sub-300ms interaction latency (barge-in, avatar animation).
- Smooth, custom animations (breathing avatar, spatial audio cues, haptics).
- Rust FFI for the core (local cache, E2EE, CRDT) for native-speed work.
- A single codebase to keep a small team moving fast.

## Decision

Use **Flutter (Dart, Impeller renderer)** for the iOS + Android client in v1. Use `flutter_rust_bridge` to call into the Rust core for performance-critical paths.

## Consequences

### Positive
- Single codebase for iOS + Android with near-native performance on Impeller.
- Rive + Flutter animation stack is excellent for the avatar presence work.
- `flutter_rust_bridge` gives us native-speed Rust with type-safe bindings.
- Faster iteration than React Native for custom rendering; no JS bridge bottleneck.

### Negative / trade-offs
- Smaller talent pool than React Native.
- Some platform integrations (contacts, share-sheet, WebRTC) require platform channel code.
- Dart is a less familiar language than TS for web-leaning engineers.

### Neutral
- Revisit post-v1 for web/desktop via Flutter or a separate stack.

## Alternatives considered

- **React Native.** Rejected: JS bridge latency, weaker custom-animation story, poorer fit for voice-first "snappy" feel.
- **Native (Swift + Kotlin).** Rejected: team size cannot sustain two codebases in v1.
- **Capacitor/PWA.** Rejected: voice UX and native integrations are too constrained in browser.

## Links

- Related docs: [`../01-architecture.md`](../01-architecture.md), [`../03-voice-ux.md`](../03-voice-ux.md)
