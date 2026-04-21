// Package waimport is the M3 WhatsApp export importer.
//
// Scope (docs/07-integrations.md, docs/10-non-goals.md):
//   - Accepts WhatsApp's first-party chat-export format (.zip or .txt).
//   - Parses ENTIRELY on-device; the server-side worker does nothing
//     more than record the batch, verify consent, and coordinate state.
//     Actual parsing is driven by the Flutter client via flutter_rust_bridge.
//   - NEVER talks to WhatsApp servers. Any dependency on whatsmeow,
//     baileys, mtproto, or similar is a build-time failure (CI enforces).
//
// Non-goals (explicit):
//   - Real-time WhatsApp message sync.
//   - Reading personal chats directly from WhatsApp.
//   - Any use of unofficial / scraping clients.
package waimport
