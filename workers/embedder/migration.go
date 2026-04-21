package embedder

import (
	"errors"
	"fmt"
	"time"
)

// ModelVersion is an opaque identifier (e.g. "bge-small-en-v1.5"). The
// migration plan dual-writes across two versions for a bounded window.
type ModelVersion string

// MigrationPlan is a minimal state machine for rolling an embedder upgrade.
// It lives on a per-user basis so users can be migrated in waves without
// serializing the fleet.
//
// Invariants:
//   - `From` is the currently-serving model. Reads fall back to it until
//     a user's rows are fully migrated.
//   - `To` is the new model. When `CompletedAt != nil`, `To` is the new
//     currently-serving model and reads against `From` are garbage-
//     collected in a follow-up sweep.
//   - A plan with `From == To` is a no-op; callers should reject it.
type MigrationPlan struct {
	UserID      string
	From        ModelVersion
	To          ModelVersion
	StartedAt   time.Time
	CompletedAt *time.Time
	// Per-user throttle: maximum re-embed requests/minute the client is
	// permitted to submit. Client enforces; server checks.
	ReEmbedPerMinute int
}

// Validate fails closed on nonsensical plans.
func (p *MigrationPlan) Validate() error {
	if p == nil {
		return errors.New("embedder: nil migration plan")
	}
	if p.UserID == "" {
		return errors.New("embedder: plan missing user id")
	}
	if p.From == "" || p.To == "" {
		return errors.New("embedder: plan missing model versions")
	}
	if p.From == p.To {
		return fmt.Errorf(
			"embedder: From == To == %q — plan is a no-op", p.From)
	}
	if p.ReEmbedPerMinute <= 0 {
		return errors.New("embedder: re-embed rate must be > 0")
	}
	return nil
}

// Active reports whether the plan is still accepting re-embed requests.
func (p *MigrationPlan) Active() bool {
	return p != nil && p.CompletedAt == nil
}
