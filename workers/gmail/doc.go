// Package gmail is the M3 Gmail ingest worker.
//
// Scope (docs/07-integrations.md, docs/12-milestones.md M3):
//   - Restricted OAuth scope `gmail.readonly` only.
//   - User-chosen Gmail label filters — no wholesale mailbox reads.
//   - Batch processing, not real-time. The worker is invoked on a job,
//     does a bounded unit of work, and exits.
//   - NO message bodies leave the device. The worker extracts only
//     subject + participant-address metadata and stream-sends it through
//     the on-device redaction pipeline via the client; the SERVER-side
//     worker coordinates the job (cursor, batch row, consent check) and
//     never touches plaintext.
//   - Failing closed: every unit-of-work starts with a consent check
//     against `workers/common.ConsentGrant.RequireAllows`.
//
// Non-goals (explicit):
//   - Real-time Gmail sync (out of scope for v1).
//   - Sending mail (we are read-only).
//   - Any access outside the user-chosen labels.
package gmail
