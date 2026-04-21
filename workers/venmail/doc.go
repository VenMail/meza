// Package venmail is the Mezaam ingest worker for the Venmail email platform.
//
// # Architecture
//
// This worker authenticates with the Venmail Agent API using a scoped bearer
// token (format: ma-vm_<prefix>_<secret>, scopes: inbox:read, thread:read).
// It pulls email threads in chronological batches and emits two kinds of
// signals:
//
//  1. ThreadEnvelope — the thread body (already PII-redacted on-device via the
//     Venmail mobile app's redaction pass, or server-side via the ThreadBody
//     consent grant) destined for the career-signal extractor.
//
//  2. EmailSignal — sender domain + subject patterns destined for the social
//     network detector.
//
// # Privacy invariants
//
//   - The worker reads ONLY threads within the folders the user authorises
//     (inbox, sent — never spam, trash, draft).
//   - Thread bodies are never stored raw; they are chunked and sent to the
//     on-device redaction endpoint before being emitted as ThreadEnvelope.
//   - The bearer token is rotated after each successful batch; the revoke
//     endpoint is called on non-retriable errors.
//   - Google credentials are never held by this worker — Venmail handles
//     the Google OAuth flow and issues us a Venmail-scoped token only.
//
// # Venmail API reference (base: https://api.venmail.io/v1)
//
//   GET /agent/threads?folder=inbox&limit=50&cursor=<cursor>
//   GET /agent/threads/<id>
//   POST /agent/token/rotate
//   POST /agent/token/revoke
package venmail
