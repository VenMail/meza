// Package embedder is a small coordinator for the batched server-side
// re-embedding path.
//
// Note: production embeddings are computed ON DEVICE over redacted text
// (ADR 0010). This worker exists to handle the rare cases where the server
// needs to re-embed — specifically, during a rolling upgrade of the
// embedding model (ADR 0009), where old rows must be re-embedded against
// the new model while still serving reads against both versions.
//
// Even in that case, the SERVER cannot re-embed because it never had the
// redacted plaintext. What this worker does is COORDINATE the migration:
// mark rows as needing re-embedding, throttle client-driven re-embed
// requests, and update memory_version once a user's full set has been
// migrated.
//
// This package does NOT call any LLM API and does NOT bundle an embedding
// model. If it did either, the architectural fitness function in CI would
// fail the build.
package embedder
