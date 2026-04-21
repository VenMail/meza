package photo

import (
	"errors"
	"fmt"
	"math"

	"github.com/mezaam/mezaam/workers/common"
)

// Envelope is the per-photo payload the client uploads. Contains only
// coarse metadata. No pixels, no exact coordinates, no face vectors.
type Envelope struct {
	// Client-issued opaque id stable across re-uploads.
	PhotoID string
	// Unix seconds the photo was taken (from EXIF). Required.
	TakenAtUnix int64
	// Coarse location bucket, computed on-device by rounding lat/long to
	// a ~1 km grid cell. NIL is allowed (GPS off, indoor, etc.).
	CoarseLocation *CoarseLocation
	// Short scene tag ids produced by the on-device classifier (e.g.
	// "beach", "birthday", "concert"). Drawn from a fixed vocabulary;
	// the coordinator verifies membership.
	SceneTagIDs []string
}

// CoarseLocation is a quantized location bucket. The grid size is set
// client-side; the server only records whatever it receives.
type CoarseLocation struct {
	// Integer grid cell coordinates — NOT lat/long. A cell is ~1 km.
	GridX int
	GridY int
}

// CoordinatorConfig bounds a batch.
type CoordinatorConfig struct {
	// Maximum envelopes per invocation. Keeps per-call work bounded.
	MaxEnvelopesPerBatch int
	// Allowlist of scene tag ids the client is authorized to emit.
	// Anything outside this list is rejected as a defense-in-depth check.
	AllowedSceneTagIDs []string
}

// DefaultCoordinatorConfig returns a sane starting point with the v1
// scene-tag vocabulary. Keep the list short; drift is a drift of the
// client's shipped classifier and must be reviewed when updated.
func DefaultCoordinatorConfig() CoordinatorConfig {
	return CoordinatorConfig{
		MaxEnvelopesPerBatch: 1000,
		AllowedSceneTagIDs: []string{
			"birthday", "wedding", "graduation", "holiday", "travel",
			"beach", "mountain", "city", "concert", "family_meal",
			"sport", "pet", "nature", "night", "indoor",
		},
	}
}

func (c CoordinatorConfig) allowed(tag string) bool {
	for _, a := range c.AllowedSceneTagIDs {
		if a == tag {
			return true
		}
	}
	return false
}

// Ingest processes one batch of envelopes under a consent grant. The
// callback is invoked for each accepted envelope — the real integration
// pipes these into the memory capture path on the client.
func Ingest(
	cfg CoordinatorConfig,
	grant *common.ConsentGrant,
	envelopes []Envelope,
	accept func(Envelope) error,
) (int, error) {
	if grant == nil {
		return 0, errors.New("photo: nil consent grant")
	}
	if grant.Channel != common.ChannelPhotoLibrary {
		return 0, fmt.Errorf(
			"photo: grant channel is %q, expected photo_library", grant.Channel)
	}
	// Need BOTH data types for a useful photo memory: Exif for the when,
	// SceneTags for the what. Missing either → refuse the whole batch.
	if err := grant.RequireAllows(common.DataTypeExif); err != nil {
		return 0, fmt.Errorf("photo: %w", err)
	}
	if err := grant.RequireAllows(common.DataTypeSceneTags); err != nil {
		return 0, fmt.Errorf("photo: %w", err)
	}

	if len(envelopes) > cfg.MaxEnvelopesPerBatch {
		return 0, fmt.Errorf(
			"photo: batch of %d exceeds per-call cap %d",
			len(envelopes), cfg.MaxEnvelopesPerBatch)
	}

	accepted := 0
	for i, env := range envelopes {
		if env.PhotoID == "" {
			return accepted, fmt.Errorf("photo: envelope %d missing PhotoID", i)
		}
		if env.TakenAtUnix <= 0 {
			return accepted, fmt.Errorf("photo: envelope %d missing TakenAtUnix", i)
		}
		for _, tag := range env.SceneTagIDs {
			if !cfg.allowed(tag) {
				return accepted, fmt.Errorf(
					"photo: envelope %d has disallowed scene tag %q", i, tag)
			}
		}
		if env.CoarseLocation != nil {
			if !isSaneCell(env.CoarseLocation) {
				return accepted, fmt.Errorf(
					"photo: envelope %d has out-of-range coarse location", i)
			}
		}
		if accept != nil {
			if err := accept(env); err != nil {
				return accepted, fmt.Errorf("photo: accept envelope %d: %w", i, err)
			}
		}
		accepted++
	}
	return accepted, nil
}

// isSaneCell rejects obviously impossible grid cells. Clients quantize
// lat ∈ [-90, 90] and lng ∈ [-180, 180] to ~1km cells; bounds are generous.
func isSaneCell(c *CoarseLocation) bool {
	const bound = 50_000 // way past any legal cell
	return math.Abs(float64(c.GridX)) < bound && math.Abs(float64(c.GridY)) < bound
}
