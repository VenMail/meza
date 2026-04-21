# 0012 — On-device STT: Zipformer-Small via sherpa-onnx, with a 5-layer latency stack

- **Status:** Accepted
- **Date:** 2026-04-17
- **Deciders:** core

## Context

M1 (`docs/12-milestones.md`) and the voice-UX brief (`docs/03-voice-ux.md`) commit us to:

- Continuous VAD, no press-to-talk.
- Barge-in that ducks TTS to 0 in <80 ms.
- Total user-spoke-to-meza-spoke p50 under 700 ms.
- $/DAU under $0.03 marginal (`docs/06-cost-budgets.md`).

M1 originally defaulted to Deepgram Nova-3 or Groq Whisper for STT, with platform-native fallback. Both are cloud-first and cost per second. At 15 turns/day that is a material fraction of the marginal budget, and neither gives us the closed loop we need for the cache ladder: cloud Whisper cannot inject **hotwords sourced from the user's own memory graph** cheaply, and a cloud round-trip is a latency floor we cannot compress below the network RTT.

Meanwhile the [`core/memory/`](../../core/memory/) spine landed in M2 (`docs/13-m2-scope.md`) gives us something a cloud STT cannot easily consume: a per-user `PeopleGraph` of display-handles and an `L3UserCache` of recent topic embeddings. Feeding these as **decoder hotwords** to an on-device streaming model materially lowers WER on the turns that actually matter to the product (people's names, ongoing topics).

The v2 plan sketch the team shared (audio fingerprint cache → L0 intent → Zipformer + hotwords → personal adapter → spectral-subtraction barge-in) prices out at ~30 MB bundled vs ~75 MB for Whisper-tiny, with ~7% WER vs ~14%, and 5–200 ms across the cache ladder. That is the stack we want.

## Decision

On-device streaming STT for v1 is **Zipformer-Small via sherpa-onnx**, wired through a new `core/stt/` crate that exposes five layers in front of the decoder (numbering mirrors the cache ladder in `docs/02-cache-architecture.md`, prefixed `S` so it does not collide):

- **S-1 Audio fingerprint cache** — chromaprint-style fingerprint over the last ~2 s of mic audio, keyed to a previously decoded transcript. 0 MB bundle cost, target p95 5 ms. Useful for the genuinely-identical re-issues (wake word, short commands) that otherwise waste a 200 ms decode.
- **S0 Intent classifier** — the existing BERT-tiny L0 from `core/cache/src/intent.rs`. Used here to narrow the Zipformer vocabulary (wake/command branches get a clamped lexicon, smalltalk gets the full one). ~10 ms.
- **S1 Zipformer-Small + hotwords** — sherpa-onnx's streaming Zipformer-Small (INT8), with hotwords assembled per turn from (a) `PeopleGraph.display_handles` (opaque ids mapped to on-device names), (b) recent `L3UserCache` topic entities, and (c) a small built-in vocabulary ("Meza", command verbs). ~200 ms p95 on mid-tier Android.
- **S2 Personal adapter** (optional, post-50-corrections) — a small LoRA-style adapter bundled alongside the model once the user has enough correction feedback to train it offline. ~2 MB.
- **S3 Barge-in spectral subtraction** — 0 MB online filter on the mic input that subtracts the current TTS spectrum, letting VAD fire on user speech while Meza is still speaking. Enables the <80 ms duck target without full echo cancellation.

Total bundle cost: **~30 MB** (Zipformer INT8) + **~2 MB** (adapter, opt-in) vs the ~75 MB of Whisper-tiny.

The `core/stt/` crate ships the traits and the S-1/S0 layers (pure Rust, no model weights). The Zipformer-in-sherpa wiring lands as a `flutter_rust_bridge`-backed implementation of `StreamingStt` on the client — the server-side crate intentionally has no native-library dependencies so `cargo test --workspace` stays hermetic.

## Consequences

### Positive
- WER drops ~halved on the high-value turns (people's names, recurring topics) because hotwords are sourced from the user's own memory graph.
- Cache hit path (S-1) turns most repeat turns into 5 ms operations — below human perceptible latency.
- No per-second cloud STT bill. $/DAU marginal cost drops by 0.3–1.0 ¢ depending on user talkativeness.
- Bundle size is within the 50 MB per-dependency budget from `docs/10-non-goals.md` without needing a new ADR.
- Hotwords close the architectural loop: M2's memory spine becomes an input to the voice pipeline, not just its output.

### Negative / trade-offs
- We now maintain an on-device model artifact. A quantized Zipformer-Small release cadence is slower than a cloud provider's; expect 2–4 model bumps per year.
- First-party model means first-party responsibility: failure modes now include "the decoder crashed on this phone" with no cloud fallback to paper over. We keep platform-native STT (iOS `SFSpeechRecognizer`, Android `SpeechRecognizer`) as an emergency fallback only.
- Personal adapter is a privacy surface we did not previously have. Training happens on-device with local corrections only; the adapter file itself is treated as user secret and included in the `forget` purge sweep.
- Hotwords make the STT result dependent on the `memory_version`. Stale hotwords lower WER for a few turns; we accept this over the cost of cloud round-trips.

### Neutral
- The S-1 audio fingerprint cache is tiny enough to live in the on-device `Automerge` CRDT store (ADR 0011); no new store.
- sherpa-onnx is permissively licensed (Apache-2.0) and widely deployed.

## Alternatives considered

- **Whisper-tiny (Groq) cloud.** Rejected: per-second billing, 200–400 ms network floor, cannot consume hotwords from the user's memory graph.
- **Whisper-tiny on-device (whisper.cpp / CoreML).** Rejected: 75 MB bundle, ~14% WER, no streaming partial-hypothesis stream that the prefetch scheduler can consume.
- **Vosk / Kaldi.** Rejected: larger models for comparable WER, less active hotword support, slower cadence of releases.
- **Platform-native only (iOS `SFSpeechRecognizer` / Android `SpeechRecognizer`).** Rejected as the primary — WER is respectable but wildly inconsistent across Android OEMs, and no hotword API. Kept as emergency fallback.
- **Deepgram Nova-3 cloud.** Rejected: best-in-class accuracy but premium pricing and same hotword limitation as Whisper.

## Links

- Spec: [`../03-voice-ux.md`](../03-voice-ux.md), [`../12-milestones.md`](../12-milestones.md) M1
- Cache ladder: [`../02-cache-architecture.md`](../02-cache-architecture.md) (STT layers mirror the L-numbering with `S` prefix)
- Memory spine: [`../13-m2-scope.md`](../13-m2-scope.md) (hotword source)
- Related ADRs: [0004](0004-bert-semantic-cache.md), [0008](0008-pgvector-age.md), [0011](0011-automerge-crdt.md)
