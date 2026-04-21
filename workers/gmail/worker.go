package gmail

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/mezaam/mezaam/workers/common"
)

// Config is the per-invocation configuration for a Gmail ingest batch.
//
// LabelFilter is REQUIRED and must be non-empty. A Gmail import without a
// label filter would reach into the entire mailbox; that is explicitly
// forbidden by the product brief. The worker refuses to run with an empty
// filter rather than defaulting to "INBOX".
type Config struct {
	// Max messages to process per invocation. Bounds worker cost.
	BatchSize int
	// Gmail labels the user has authorized. Empty = fail closed.
	LabelFilter []string
	// How long to run before yielding back to the scheduler.
	MaxWallClock time.Duration
}

// DefaultConfig is a sane starting point. Still requires LabelFilter.
func DefaultConfig() Config {
	return Config{
		BatchSize:    500,
		MaxWallClock: 4 * time.Minute,
	}
}

// Validate reports whether the config is usable. Fails closed on empty filter.
func (c Config) Validate() error {
	if c.BatchSize <= 0 {
		return errors.New("gmail: batch size must be > 0")
	}
	if len(c.LabelFilter) == 0 {
		return errors.New("gmail: label filter must be non-empty (no wholesale reads)")
	}
	if c.MaxWallClock <= 0 {
		return errors.New("gmail: max wall-clock must be > 0")
	}
	return nil
}

// EmitEvent is a handle the worker calls for each extracted metadata
// item. The client-side subscriber redacts and embeds on-device; the
// server worker only produces opaque envelopes. We inject the emitter as
// a function so tests can observe without standing up a transport.
type EmitEvent func(ctx context.Context, envelope MetadataEnvelope) error

// MetadataEnvelope is the shape the worker emits per message. It
// contains ONLY the coarse metadata the grant authorizes. Message bodies
// never live in this struct.
type MetadataEnvelope struct {
	// Opaque per-message id as issued by Gmail. Not PII on its own, but
	// routed through client-side redaction for defense in depth.
	MessageID string
	// Subject + participant list are carried as raw bytes — the client
	// runs PII redaction (ADR 0010) before any of this becomes a memory.
	SubjectRaw string
	// Participant list is short; retained as raw until redaction.
	ParticipantsRaw []string
	// Unix seconds. Coarse enough to not be PII but useful for temporal
	// ordering in the memory timeline.
	ReceivedAtUnix int64
	// Which of the user-chosen labels this message matched. Useful for
	// the ingest UI ("imported from 'family'").
	MatchedLabels []string
}

// RawMessage is the minimum shape the worker needs from whatever
// Gmail-API transport sits underneath. Keeping the worker abstracted
// over this (rather than over *gmail.Service directly) means:
//
//  1. Tests don't need a real Google account.
//  2. The real transport (google.golang.org/api/gmail/v1) drops in as
//     a thin adapter when OAuth credentials are wired.
//  3. We can swap to an export-file adapter for dev without the worker
//     caring.
type RawMessage struct {
	ID           string
	InternalDate int64    // Gmail returns this in milliseconds; we accept either — normalize in Extract.
	LabelIDs     []string // Gmail label IDs that matched this message.
	// Headers: normalized to lowercase keys. The worker only reads
	// "from", "to", "cc", "subject" — never "Received", which would
	// leak routing metadata to logs.
	Headers map[string]string
}

// MessageSource is the transport abstraction. A production deployment
// implements this against gmail/v1 under the restricted `gmail.readonly`
// scope. Tests and the dev harness use a fake source.
type MessageSource interface {
	// FetchBatch returns up to `n` messages that match ANY of the
	// given Gmail label ids, starting after `cursor` (opaque; the
	// source owns the format). On the first page, `cursor == ""`.
	// Returns the messages, the next cursor, and any error.
	FetchBatch(
		ctx context.Context,
		labelIDs []string,
		n int,
		cursor string,
	) (msgs []RawMessage, nextCursor string, err error)
}

// Worker runs one ingest batch end-to-end.
type Worker struct {
	Cfg    Config
	Grant  *common.ConsentGrant
	Batch  *common.IngestBatch
	Source MessageSource
	Emit   EmitEvent
}

// Run processes one invocation. Returns nil on successful yield OR
// completion; returns an error only on unrecoverable failures. The
// caller (a cron/queue scheduler) uses the error to decide retry vs
// failure.
//
// Budget enforcement:
//   - Hard cap: Cfg.BatchSize messages per invocation.
//   - Soft cap: Cfg.MaxWallClock — once exceeded, yield with nil error
//     and a cursor persisted on Batch.Cursor (written by the caller).
func (w *Worker) Run(ctx context.Context) error {
	if w == nil || w.Grant == nil || w.Batch == nil {
		return errors.New("gmail: nil worker or missing grant/batch")
	}
	if err := w.Cfg.Validate(); err != nil {
		return err
	}
	if err := w.Grant.RequireAllows(common.DataTypeSubjectMetadata); err != nil {
		return fmt.Errorf("gmail: %w", err)
	}
	if w.Grant.Channel != common.ChannelGmail {
		return fmt.Errorf(
			"gmail: grant channel is %q, expected gmail — refusing to run",
			w.Grant.Channel,
		)
	}
	if w.Source == nil {
		return errors.New("gmail: message source is nil")
	}

	deadline := time.Now().Add(w.Cfg.MaxWallClock)
	cursor := ""
	processed := 0

	for processed < w.Cfg.BatchSize {
		if ctx.Err() != nil {
			return ctx.Err()
		}
		if time.Now().After(deadline) {
			// Soft yield: not an error. The scheduler will resume us.
			return nil
		}

		remaining := w.Cfg.BatchSize - processed
		page := remaining
		if page > 100 {
			page = 100 // Gmail's typical list-messages page size.
		}

		msgs, next, err := w.Source.FetchBatch(ctx, w.Cfg.LabelFilter, page, cursor)
		if err != nil {
			return fmt.Errorf("gmail: fetch: %w", err)
		}
		if len(msgs) == 0 {
			// Done — no more messages for this filter.
			return nil
		}

		for i := range msgs {
			env, err := Extract(&msgs[i])
			if err != nil {
				// Skip malformed rows rather than fail the whole batch.
				// Emit a counted "ingest.skip" event in real deployment.
				continue
			}
			env.MatchedLabels = intersect(w.Cfg.LabelFilter, msgs[i].LabelIDs)
			if w.Emit != nil {
				if err := w.Emit(ctx, env); err != nil {
					return fmt.Errorf("gmail: emit %s: %w", env.MessageID, err)
				}
			}
			processed++
			if processed >= w.Cfg.BatchSize {
				break
			}
		}

		if next == "" {
			// Caller is out of pages.
			return nil
		}
		cursor = next
	}
	return nil
}

// Extract converts a raw Gmail-shaped message into the coarse metadata
// envelope the downstream (on-device) pipeline consumes. This is the
// real extraction logic: header selection, timestamp normalization,
// participant collection, fail-closed on missing required fields.
//
// Invariants:
//   - Message bodies are NEVER read here. The Gmail fetcher must request
//     `format=metadata` so the `.Payload.Body.Data` field is empty;
//     this function operates on headers only.
//   - "from" is always the first participant. If absent, extraction fails.
//   - Timestamps are normalized to seconds-since-epoch. Gmail's
//     InternalDate is typically milliseconds; values > 1e12 are treated
//     as ms and divided by 1000.
func Extract(m *RawMessage) (MetadataEnvelope, error) {
	if m == nil {
		return MetadataEnvelope{}, errors.New("gmail: nil raw message")
	}
	if m.ID == "" {
		return MetadataEnvelope{}, errors.New("gmail: message missing ID")
	}

	// Headers: Gmail returns them case-sensitive; the transport adapter
	// normalizes to lowercase keys before we see them.
	from := strings.TrimSpace(m.Headers["from"])
	if from == "" {
		return MetadataEnvelope{}, errors.New("gmail: message missing 'from' header")
	}
	subject := strings.TrimSpace(m.Headers["subject"])

	var participants []string
	participants = append(participants, from)
	participants = append(participants, splitAddrs(m.Headers["to"])...)
	participants = append(participants, splitAddrs(m.Headers["cc"])...)
	participants = dedupePreservingOrder(participants)

	ts := m.InternalDate
	if ts > 1_000_000_000_000 {
		ts /= 1000 // ms → s
	}
	if ts <= 0 {
		return MetadataEnvelope{}, errors.New("gmail: message missing InternalDate")
	}

	return MetadataEnvelope{
		MessageID:       m.ID,
		SubjectRaw:      subject,
		ParticipantsRaw: participants,
		ReceivedAtUnix:  ts,
	}, nil
}

// splitAddrs splits a comma-separated address list ("alice <a@x>, bob <b@y>")
// into trimmed, lowercased addresses. We keep the display names attached
// since the on-device redaction pipeline is what strips them.
func splitAddrs(header string) []string {
	if header == "" {
		return nil
	}
	parts := strings.Split(header, ",")
	out := make([]string, 0, len(parts))
	for _, p := range parts {
		if t := strings.TrimSpace(p); t != "" {
			out = append(out, t)
		}
	}
	return out
}

// dedupePreservingOrder removes later duplicates, matching on the email
// address portion (case-insensitive). "Alice <alice@x>" and "alice@x"
// dedupe to the first occurrence; display name differences are ignored.
// The first occurrence's decoration is kept because it's the one the
// user most likely recognizes.
func dedupePreservingOrder(xs []string) []string {
	seen := make(map[string]struct{}, len(xs))
	out := make([]string, 0, len(xs))
	for _, x := range xs {
		key := strings.ToLower(addressOf(x))
		if _, ok := seen[key]; ok {
			continue
		}
		seen[key] = struct{}{}
		out = append(out, x)
	}
	return out
}

// addressOf returns the bare email address from a "Name <addr>" string,
// or the input unchanged if there are no angle brackets. Whitespace is
// trimmed. This is a string-level extraction — it does not validate the
// address shape, which is the on-device redaction pipeline's job.
func addressOf(s string) string {
	s = strings.TrimSpace(s)
	if i := strings.IndexByte(s, '<'); i >= 0 {
		if j := strings.IndexByte(s[i:], '>'); j > 0 {
			return strings.TrimSpace(s[i+1 : i+j])
		}
	}
	return s
}

func intersect(a, b []string) []string {
	if len(a) == 0 || len(b) == 0 {
		return nil
	}
	set := make(map[string]struct{}, len(a))
	for _, x := range a {
		set[x] = struct{}{}
	}
	out := make([]string, 0)
	for _, y := range b {
		if _, ok := set[y]; ok {
			out = append(out, y)
		}
	}
	return out
}
