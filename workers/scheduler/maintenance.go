package scheduler

import (
	"context"
	"errors"
	"fmt"
	"time"
)

// Config bounds a maintenance pass. All durations are advisory — the
// runtime calling this worker enforces the actual cadence.
type Config struct {
	// How often the runtime expects to call Run. Used as the ceiling
	// on how many expired suppressions we scan per pass.
	TickInterval time.Duration
	// Max suppression rows to examine per pass. Bounds worst-case cost
	// when the store is large.
	MaxSuppressionsPerTick int
	// Suppression TTL floor: any suppression older than this (by
	// its `UntilUnix`) is removed.
	SuppressionGraceSeconds int64
}

// DefaultConfig returns a sane starting point.
func DefaultConfig() Config {
	return Config{
		TickInterval:            5 * time.Minute,
		MaxSuppressionsPerTick:  1000,
		SuppressionGraceSeconds: 0, // prune once past the grant's own `UntilUnix`
	}
}

// Validate fails closed on nonsense.
func (c Config) Validate() error {
	if c.TickInterval <= 0 {
		return errors.New("scheduler: tick interval must be > 0")
	}
	if c.MaxSuppressionsPerTick <= 0 {
		return errors.New("scheduler: max suppressions per tick must be > 0")
	}
	if c.SuppressionGraceSeconds < 0 {
		return errors.New("scheduler: suppression grace must be >= 0")
	}
	return nil
}

// DayRoll reports how many per-day counters the worker rolled over
// this pass. The runtime persists the result to OTel; counts > 0 mean
// active users just got their daily nudge allowance restored.
type DayRoll struct {
	Rolled int
}

// Store is the abstraction over wherever scheduler state lives. The
// production impl is a thin wrapper over the Postgres tables that
// back the Rust EmergentScheduler's snapshot; tests inject a fake.
type Store interface {
	// RollDailyCountersAtUTCMidnight resets per-user day counters for
	// every user whose last-roll timestamp is on a different UTC day
	// than `now`. Returns how many users were rolled.
	RollDailyCountersAtUTCMidnight(ctx context.Context, now time.Time) (int, error)

	// PruneSuppressions removes suppressions whose `UntilUnix` is at
	// or before `cutoff`. Returns the number of rows removed.
	PruneSuppressions(ctx context.Context, cutoff int64, limit int) (int, error)
}

// Worker runs one maintenance pass against a Store.
type Worker struct {
	Cfg   Config
	Store Store
}

// Run performs one pass. Returns nil on success, an error if the
// underlying store fails. Safe to call concurrently; the Store is
// expected to serialize updates internally.
func (w *Worker) Run(ctx context.Context) (DayRoll, error) {
	if w == nil || w.Store == nil {
		return DayRoll{}, errors.New("scheduler: nil worker or store")
	}
	if err := w.Cfg.Validate(); err != nil {
		return DayRoll{}, err
	}
	if ctx.Err() != nil {
		return DayRoll{}, ctx.Err()
	}

	now := time.Now().UTC()
	rolled, err := w.Store.RollDailyCountersAtUTCMidnight(ctx, now)
	if err != nil {
		return DayRoll{}, fmt.Errorf("scheduler: roll daily: %w", err)
	}

	cutoff := now.Unix() - w.Cfg.SuppressionGraceSeconds
	if _, err := w.Store.PruneSuppressions(ctx, cutoff, w.Cfg.MaxSuppressionsPerTick); err != nil {
		return DayRoll{Rolled: rolled}, fmt.Errorf("scheduler: prune suppressions: %w", err)
	}

	return DayRoll{Rolled: rolled}, nil
}
