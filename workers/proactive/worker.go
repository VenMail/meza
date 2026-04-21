package proactive

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strconv"
	"time"
)

// Config for one proactive worker run.
type Config struct {
	// Base URL of the Mezaam gateway (e.g. https://api.mezaam.app).
	GatewayURL string
	// Internal service token for calling /v1/proactive/tick.
	// The gateway verifies this against MEZAAM_INTERNAL_TOKEN.
	InternalToken string
	// Max accounts to process per run (budget guard).
	MaxAccounts int
	// Per-tick HTTP timeout.
	TickTimeout time.Duration
}

func DefaultConfig() Config {
	return Config{
		MaxAccounts: 500,
		TickTimeout: 30 * time.Second,
	}
}

func (c Config) Validate() error {
	if c.GatewayURL == "" {
		return errors.New("proactive: GatewayURL is required")
	}
	if c.InternalToken == "" {
		return errors.New("proactive: InternalToken is required")
	}
	if c.MaxAccounts <= 0 {
		return errors.New("proactive: MaxAccounts must be > 0")
	}
	return nil
}

// AccountRef is a (user_id, account_id) pair the worker needs to iterate.
type AccountRef struct {
	UserID    string
	AccountID string
}

// AccountSource provides the list of active accounts to tick this run.
// Tests inject a fake; production queries Postgres.
type AccountSource interface {
	ActiveAccounts(ctx context.Context, limit int) ([]AccountRef, error)
}

// TickResult is the outcome of one gateway tick call.
type TickResult struct {
	AccountRef
	SuggestionCount int
	Err             error
}

// Worker runs one hourly proactive batch.
type Worker struct {
	Cfg    Config
	Source AccountSource
	Client *http.Client
}

func NewWorker(cfg Config, source AccountSource) *Worker {
	return &Worker{
		Cfg:    cfg,
		Source: source,
		Client: &http.Client{Timeout: cfg.TickTimeout},
	}
}

// Run iterates all active accounts and fires a proactive tick for each.
// Returns a slice of results (one per account). Never returns a top-level
// error — per-account failures are recorded in TickResult.Err so the batch
// continues even if individual ticks fail.
func (w *Worker) Run(ctx context.Context) ([]TickResult, error) {
	if err := w.Cfg.Validate(); err != nil {
		return nil, err
	}

	accounts, err := w.Source.ActiveAccounts(ctx, w.Cfg.MaxAccounts)
	if err != nil {
		return nil, fmt.Errorf("proactive: list accounts: %w", err)
	}

	results := make([]TickResult, 0, len(accounts))
	for _, acc := range accounts {
		if ctx.Err() != nil {
			break
		}
		count, tickErr := w.tick(ctx, acc)
		results = append(results, TickResult{
			AccountRef:      acc,
			SuggestionCount: count,
			Err:             tickErr,
		})
	}

	return results, nil
}

func (w *Worker) tick(ctx context.Context, acc AccountRef) (int, error) {
	body, _ := json.Marshal(map[string]string{
		"user_id":    acc.UserID,
		"account_id": acc.AccountID,
	})

	url := w.Cfg.GatewayURL + "/v1/proactive/tick"
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, url, bytes.NewReader(body))
	if err != nil {
		return 0, err
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Authorization", "Bearer "+w.Cfg.InternalToken)

	resp, err := w.Client.Do(req)
	if err != nil {
		return 0, fmt.Errorf("tick %s/%s: %w", acc.UserID, acc.AccountID, err)
	}
	defer resp.Body.Close()

	if resp.StatusCode != http.StatusOK {
		return 0, fmt.Errorf("tick %s/%s: HTTP %d", acc.UserID, acc.AccountID, resp.StatusCode)
	}

	respBody, err := io.ReadAll(io.LimitReader(resp.Body, 4096))
	if err != nil {
		return 0, err
	}

	var payload struct {
		SuggestionCount int `json:"suggestion_count"`
	}
	if err := json.Unmarshal(respBody, &payload); err != nil {
		return 0, err
	}
	return payload.SuggestionCount, nil
}

// ---------------------------------------------------------------------------
// Stats helpers
// ---------------------------------------------------------------------------

// Summary returns aggregated stats for a batch run.
type Summary struct {
	TotalAccounts    int
	SuccessfulTicks  int
	FailedTicks      int
	TotalSuggestions int
}

func Summarize(results []TickResult) Summary {
	s := Summary{TotalAccounts: len(results)}
	for _, r := range results {
		if r.Err != nil {
			s.FailedTicks++
		} else {
			s.SuccessfulTicks++
			s.TotalSuggestions += r.SuggestionCount
		}
	}
	return s
}

func (s Summary) LogLine() string {
	return fmt.Sprintf(
		"proactive batch: %d accounts, %d ok, %d failed, %d suggestions generated",
		s.TotalAccounts, s.SuccessfulTicks, s.FailedTicks, s.TotalSuggestions,
	)
}

// ---------------------------------------------------------------------------
// MaxAccountsFromEnv is a convenience parser for the env-var budget cap.
// ---------------------------------------------------------------------------

func MaxAccountsFromEnv(env string, defaultVal int) int {
	if env == "" {
		return defaultVal
	}
	n, err := strconv.Atoi(env)
	if err != nil || n <= 0 {
		return defaultVal
	}
	return n
}
