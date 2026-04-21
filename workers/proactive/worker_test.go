package proactive

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"testing"
)

// fakeSource returns a fixed list of accounts.
type fakeSource struct {
	accounts []AccountRef
}

func (f *fakeSource) ActiveAccounts(_ context.Context, limit int) ([]AccountRef, error) {
	out := f.accounts
	if len(out) > limit {
		out = out[:limit]
	}
	return out, nil
}

func testConfig(gatewayURL string) Config {
	return Config{
		GatewayURL:    gatewayURL,
		InternalToken: "test-internal-token",
		MaxAccounts:   100,
		TickTimeout:   5 * 1000 * 1000 * 1000, // 5s
	}
}

func TestWorker_TicksAllAccounts(t *testing.T) {
	tickCount := 0
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/v1/proactive/tick" {
			t.Errorf("unexpected path: %s", r.URL.Path)
		}
		if r.Header.Get("Authorization") != "Bearer test-internal-token" {
			t.Errorf("missing or wrong auth header")
		}
		tickCount++
		w.Header().Set("Content-Type", "application/json")
		json.NewEncoder(w).Encode(map[string]int{"suggestion_count": 2})
	}))
	defer server.Close()

	accounts := []AccountRef{
		{UserID: "user-1", AccountID: "acc-1"},
		{UserID: "user-2", AccountID: "acc-2"},
	}

	w := NewWorker(testConfig(server.URL), &fakeSource{accounts: accounts})
	results, err := w.Run(context.Background())
	if err != nil {
		t.Fatalf("Run error: %v", err)
	}
	if tickCount != 2 {
		t.Errorf("expected 2 ticks, got %d", tickCount)
	}
	sum := Summarize(results)
	if sum.TotalSuggestions != 4 {
		t.Errorf("expected 4 total suggestions (2×2), got %d", sum.TotalSuggestions)
	}
	if sum.FailedTicks != 0 {
		t.Errorf("expected 0 failures, got %d", sum.FailedTicks)
	}
}

func TestWorker_ContinuesOnPartialFailure(t *testing.T) {
	callCount := 0
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		callCount++
		if callCount == 1 {
			// First account: simulate gateway error.
			http.Error(w, "internal error", http.StatusInternalServerError)
			return
		}
		w.Header().Set("Content-Type", "application/json")
		json.NewEncoder(w).Encode(map[string]int{"suggestion_count": 1})
	}))
	defer server.Close()

	accounts := []AccountRef{
		{UserID: "user-bad", AccountID: "acc-bad"},
		{UserID: "user-ok", AccountID: "acc-ok"},
	}

	w := NewWorker(testConfig(server.URL), &fakeSource{accounts: accounts})
	results, err := w.Run(context.Background())
	if err != nil {
		t.Fatalf("Run should not error: %v", err)
	}
	sum := Summarize(results)
	if sum.FailedTicks != 1 {
		t.Errorf("expected 1 failure, got %d", sum.FailedTicks)
	}
	if sum.SuccessfulTicks != 1 {
		t.Errorf("expected 1 success, got %d", sum.SuccessfulTicks)
	}
}

func TestWorker_RespectsMaxAccounts(t *testing.T) {
	tickCount := 0
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		tickCount++
		json.NewEncoder(w).Encode(map[string]int{"suggestion_count": 0})
	}))
	defer server.Close()

	// 5 accounts but MaxAccounts = 3.
	accounts := make([]AccountRef, 5)
	for i := range accounts {
		accounts[i] = AccountRef{UserID: "u", AccountID: "a"}
	}
	cfg := testConfig(server.URL)
	cfg.MaxAccounts = 3

	w := NewWorker(cfg, &fakeSource{accounts: accounts})
	w.Run(context.Background())

	if tickCount != 3 {
		t.Errorf("expected 3 ticks (MaxAccounts cap), got %d", tickCount)
	}
}

func TestWorker_ValidateRejectsEmptyConfig(t *testing.T) {
	cfg := Config{}
	if err := cfg.Validate(); err == nil {
		t.Error("expected validation error for empty config")
	}
}

func TestSummarize_LogLine(t *testing.T) {
	results := []TickResult{
		{SuggestionCount: 2},
		{SuggestionCount: 0, Err: nil},
		{Err: fmt.Errorf("boom")},
	}
	sum := Summarize(results)
	line := sum.LogLine()
	if line == "" {
		t.Error("expected non-empty log line")
	}
}
