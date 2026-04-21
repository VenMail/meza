package venmail

import (
	"context"
	"testing"
	"time"

	"github.com/mezaam/mezaam/workers/common"
)

// fakeSource is a deterministic ThreadSource for tests.
type fakeSource struct {
	stubs  []ThreadStub
	thread *Thread
}

func (f *fakeSource) FetchThreadList(
	_ context.Context, _ string, cursor string, limit int,
) ([]ThreadStub, string, error) {
	if cursor != "" {
		return nil, "", nil
	}
	out := f.stubs
	if len(out) > limit {
		out = out[:limit]
	}
	return out, "", nil
}

func (f *fakeSource) FetchThread(_ context.Context, _ string) (*Thread, error) {
	return f.thread, nil
}

func activeGrant(channel common.Channel) *common.ConsentGrant {
	return &common.ConsentGrant{
		ID:        "grant-1",
		UserID:    "user-1",
		Channel:   channel,
		DataTypes: []common.DataType{common.DataTypeThreadBody, common.DataTypeCareerSignal},
	}
}

func fakeBatch(channel common.Channel) *common.IngestBatch {
	return &common.IngestBatch{
		ID:             "batch-1",
		UserID:         "user-1",
		ConsentGrantID: "grant-1",
		Channel:        channel,
		Status:         common.IngestRunning,
		StartedAt:      time.Now(),
	}
}

func testConfig() Config {
	cfg := DefaultConfig()
	cfg.BearerToken = "ma-vm_test_secret"
	cfg.Folders = []string{"inbox"} // single folder so stubs aren't double-counted
	return cfg
}

func TestWorker_RunEmitsThreadAndSignal(t *testing.T) {
	stub := ThreadStub{
		ID:           "thread-1",
		Subject:      "You got the job!",
		FromDomain:   "talent.acme.com",
		LatestAtUnix: 1_700_000_000,
	}
	thread := &Thread{
		ID:           "thread-1",
		Subject:      "You got the job!",
		LatestAtUnix: 1_700_000_000,
		Messages: []Message{
			{
				FromDomain: "talent.acme.com",
				PlainBody:  "Congratulations, you have been selected for the role of Staff Engineer.",
				ReceivedAt: 1_700_000_000,
			},
		},
	}

	var emittedThreads []ThreadEnvelope
	var emittedSignals []EmailSignal

	w := &Worker{
		Cfg:   testConfig(),
		Grant: activeGrant(common.ChannelVenmail),
		Batch: fakeBatch(common.ChannelVenmail),
		Source: &fakeSource{stubs: []ThreadStub{stub}, thread: thread},
		EmitThread: func(_ context.Context, e ThreadEnvelope) error {
			emittedThreads = append(emittedThreads, e)
			return nil
		},
		EmitSignal: func(_ context.Context, s EmailSignal) error {
			emittedSignals = append(emittedSignals, s)
			return nil
		},
	}

	if err := w.Run(context.Background()); err != nil {
		t.Fatalf("Run returned error: %v", err)
	}
	if len(emittedThreads) != 1 {
		t.Fatalf("expected 1 thread, got %d", len(emittedThreads))
	}
	if len(emittedSignals) != 1 {
		t.Fatalf("expected 1 signal, got %d", len(emittedSignals))
	}
	if emittedSignals[0].FromDomain != "talent.acme.com" {
		t.Errorf("expected from domain talent.acme.com, got %q", emittedSignals[0].FromDomain)
	}
}

func TestWorker_RejectsWrongChannel(t *testing.T) {
	w := &Worker{
		Cfg:    testConfig(),
		Grant:  activeGrant(common.ChannelGmail), // wrong channel
		Batch:  fakeBatch(common.ChannelVenmail),
		Source: &fakeSource{},
	}
	if err := w.Run(context.Background()); err == nil {
		t.Fatal("expected error for wrong channel, got nil")
	}
}

func TestWorker_RejectsEmptyFolders(t *testing.T) {
	cfg := DefaultConfig()
	cfg.Folders = nil
	if err := cfg.Validate(); err == nil {
		t.Fatal("expected error for empty folders, got nil")
	}
}

func TestWorker_RejectsForbiddenFolders(t *testing.T) {
	cfg := DefaultConfig()
	cfg.Folders = []string{"spam"}
	if err := cfg.Validate(); err == nil {
		t.Fatal("expected error for forbidden folder 'spam', got nil")
	}
}

func TestWorker_RejectsBadBearerToken(t *testing.T) {
	cfg := DefaultConfig()
	cfg.BearerToken = "invalid-token-without-prefix"
	if err := cfg.Validate(); err == nil {
		t.Fatal("expected error for invalid bearer token, got nil")
	}
}

func TestLightweightRedact_MasksEmailAddresses(t *testing.T) {
	input := "Hello from alice@example.com, here is your offer."
	output := lightweightRedact(input)
	if output == input {
		t.Error("expected redaction to change the text")
	}
	if containsStr(output, "alice@example.com") {
		t.Error("email address not redacted")
	}
}

func TestConcatenateBodies_TruncatesAtMaxChars(t *testing.T) {
	msgs := []Message{
		{PlainBody: "aaaa"},
		{PlainBody: "bbbb"},
		{PlainBody: "cccc"},
	}
	result := concatenateBodies(msgs, 8)
	if len(result) > 9 { // 8 chars + 1 newline
		t.Errorf("expected ≤9 chars, got %d: %q", len(result), result)
	}
}

func containsStr(haystack, needle string) bool {
	return len(haystack) >= len(needle) &&
		(haystack == needle ||
			len(haystack) > 0 && indexStr(haystack, needle) >= 0)
}

func indexStr(s, sub string) int {
	for i := 0; i <= len(s)-len(sub); i++ {
		if s[i:i+len(sub)] == sub {
			return i
		}
	}
	return -1
}
