// Package common holds types and helpers shared across all M3 ingest
// workers (gmail/, wa-import/, photo/, embedder/).
//
// The types here mirror the Rust definitions in `core/proto/src/consent.rs`
// and the Postgres schema in `infra/migrations/0004_consent_ingest.sql`.
// Keep them in lockstep: a change here without a matching change to the
// Rust side (and vice versa) will break wire compatibility.
package common

import (
	"fmt"
	"time"
)

// Channel is the closed set of ingest channels. Mirrors `Channel` in
// `core/proto/src/consent.rs` and the CHECK constraint on
// `consent_grant.channel`.
type Channel string

const (
	ChannelGmail        Channel = "gmail"
	ChannelWAExport     Channel = "wa_export"
	ChannelPhotoLibrary Channel = "photo_library"
	// ChannelVenmail processes Google mail via the Venmail agent API
	// (bearer-token scoped, no raw Google credentials held by this worker).
	ChannelVenmail Channel = "venmail"
)

// IsValid reports whether c is one of the known channels. New channels
// require an ADR + a migration; parsing unknown values must fail closed
// rather than silently accept.
func (c Channel) IsValid() bool {
	switch c {
	case ChannelGmail, ChannelWAExport, ChannelPhotoLibrary, ChannelVenmail:
		return true
	default:
		return false
	}
}

// DataType mirrors the Rust enum of the same name. A ConsentGrant carries
// a subset of these; a worker MUST NOT process a data type that isn't in
// the grant it runs under.
type DataType string

const (
	DataTypeSubjectMetadata DataType = "subject_metadata"
	DataTypeThreadSummary   DataType = "thread_summary"
	DataTypeExif            DataType = "exif"
	DataTypeSceneTags       DataType = "scene_tags"
	// DataTypeThreadBody is the redacted thread body used for career-signal
	// and social-network extraction. Requires explicit consent.
	DataTypeThreadBody DataType = "thread_body"
	// DataTypeCareerSignal is LLM-derived structured career events.
	DataTypeCareerSignal DataType = "career_signal"
	// DataTypeSocialSignal is inferred social platform presence.
	DataTypeSocialSignal DataType = "social_signal"
)

// IsValid reports whether dt is in the closed set.
func (dt DataType) IsValid() bool {
	switch dt {
	case DataTypeSubjectMetadata, DataTypeThreadSummary, DataTypeExif, DataTypeSceneTags,
		DataTypeThreadBody, DataTypeCareerSignal, DataTypeSocialSignal:
		return true
	default:
		return false
	}
}

// ConsentGrant is a client-authorized permission slip a worker runs under.
// Every piece of ingested content must trace back to exactly one grant.
type ConsentGrant struct {
	ID         string     // UUID
	UserID     string     // UUID
	PersonID   *string    // nil = user-wide grant
	Channel    Channel
	DataTypes  []DataType
	GrantedAt  time.Time
	RevokedAt  *time.Time // nil while active
}

// Active reports whether the grant currently authorizes new work.
func (g *ConsentGrant) Active() bool {
	return g.RevokedAt == nil
}

// Allows reports whether the grant authorizes the given data type right
// now (active + listed).
func (g *ConsentGrant) Allows(dt DataType) bool {
	if !g.Active() {
		return false
	}
	for _, d := range g.DataTypes {
		if d == dt {
			return true
		}
	}
	return false
}

// RequireAllows returns an error if the grant does NOT authorize dt. This
// is the shape workers should use at the top of each unit of work — fail
// closed with a message that's easy to grep.
func (g *ConsentGrant) RequireAllows(dt DataType) error {
	if !dt.IsValid() {
		return fmt.Errorf("consent: unknown data type %q", dt)
	}
	if !g.Channel.IsValid() {
		return fmt.Errorf("consent: unknown channel %q", g.Channel)
	}
	if !g.Active() {
		return fmt.Errorf("consent: grant %s for channel %s is revoked", g.ID, g.Channel)
	}
	if !g.Allows(dt) {
		return fmt.Errorf(
			"consent: grant %s does not authorize %s (allowed: %v)",
			g.ID, dt, g.DataTypes,
		)
	}
	return nil
}

// IngestStatus mirrors the Rust enum and the Postgres CHECK set.
type IngestStatus string

const (
	IngestPending   IngestStatus = "pending"
	IngestRunning   IngestStatus = "running"
	IngestSucceeded IngestStatus = "succeeded"
	IngestFailed    IngestStatus = "failed"
	IngestCancelled IngestStatus = "cancelled"
	IngestRevoked   IngestStatus = "revoked"
)

// Terminal reports whether the status is one the worker will not move off of.
func (s IngestStatus) Terminal() bool {
	switch s {
	case IngestSucceeded, IngestFailed, IngestCancelled, IngestRevoked:
		return true
	default:
		return false
	}
}

// IngestBatch is the unit of work + compliance for an ingest pass. It
// mirrors the Postgres `ingest_batch` row one-for-one.
type IngestBatch struct {
	ID             string
	UserID         string
	ConsentGrantID string
	Channel        Channel
	Status         IngestStatus
	TotalItems     *int64 // nil = unknown upstream count
	ProcessedItems int64
	StartedAt      time.Time
	FinishedAt     *time.Time
	Error          string
}

// Progress returns a privacy-preserving fraction in [0.0, 1.0]. Returns 0
// when the total is unknown so the UI shows an indeterminate bar.
func (b *IngestBatch) Progress() float64 {
	if b.TotalItems == nil || *b.TotalItems <= 0 {
		return 0.0
	}
	p := float64(b.ProcessedItems) / float64(*b.TotalItems)
	if p > 1.0 {
		return 1.0
	}
	if p < 0.0 {
		return 0.0
	}
	return p
}
