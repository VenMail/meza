package scheduler

import (
	"context"
	"errors"
	"testing"
	"time"
)

type fakeStore struct {
	rollResult int
	rollErr    error
	pruned     int
	pruneErr   error
}

func (f *fakeStore) RollDailyCountersAtUTCMidnight(_ context.Context, _ time.Time) (int, error) {
	return f.rollResult, f.rollErr
}

func (f *fakeStore) PruneSuppressions(_ context.Context, _ int64, _ int) (int, error) {
	return f.pruned, f.pruneErr
}

func TestRunHappyPath(t *testing.T) {
	w := &Worker{
		Cfg:   DefaultConfig(),
		Store: &fakeStore{rollResult: 3, pruned: 2},
	}
	out, err := w.Run(context.Background())
	if err != nil {
		t.Fatalf("unexpected: %v", err)
	}
	if out.Rolled != 3 {
		t.Errorf("want Rolled=3, got %d", out.Rolled)
	}
}

func TestRunFailsClosedOnNilStore(t *testing.T) {
	w := &Worker{Cfg: DefaultConfig()}
	if _, err := w.Run(context.Background()); err == nil {
		t.Fatal("expected error for nil store")
	}
}

func TestRunFailsClosedOnInvalidConfig(t *testing.T) {
	w := &Worker{
		Cfg: Config{
			TickInterval:            0, // invalid
			MaxSuppressionsPerTick:  1,
			SuppressionGraceSeconds: 0,
		},
		Store: &fakeStore{},
	}
	if _, err := w.Run(context.Background()); err == nil {
		t.Fatal("expected validation error")
	}
}

func TestRunSurfacesStoreRollError(t *testing.T) {
	w := &Worker{
		Cfg:   DefaultConfig(),
		Store: &fakeStore{rollErr: errors.New("db down")},
	}
	if _, err := w.Run(context.Background()); err == nil {
		t.Fatal("expected error")
	}
}

func TestRunSurfacesStorePruneError(t *testing.T) {
	w := &Worker{
		Cfg:   DefaultConfig(),
		Store: &fakeStore{rollResult: 1, pruneErr: errors.New("db down")},
	}
	_, err := w.Run(context.Background())
	if err == nil {
		t.Fatal("expected error")
	}
}

func TestRunRespectsCancelledContext(t *testing.T) {
	w := &Worker{
		Cfg:   DefaultConfig(),
		Store: &fakeStore{},
	}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if _, err := w.Run(ctx); err == nil {
		t.Fatal("expected context error")
	}
}
