// Package photo is the M3 photo-library ingest coordinator.
//
// Scope (docs/07-integrations.md, docs/05-privacy-security.md):
//   - The actual photo access happens ON DEVICE via the Flutter client.
//     EXIF parsing, scene tagging, and PII redaction all run locally; no
//     pixel bytes ever leave the device.
//   - This server-side worker coordinates the batch, verifies consent,
//     and receives opaque per-photo envelopes (timestamp + coarse location
//     bucket + scene tag ids). It never sees the image.
//   - Location is coarsened to ~1km buckets client-side. Exact lat/long
//     is never in the envelope.
//
// Non-goals (explicit):
//   - Face recognition / face matching.
//   - Any server-side image processing.
//   - OCR of photo contents.
package photo
