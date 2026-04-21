package gmail

import (
	"context"
	"errors"
	"strings"
	"testing"
	"time"

	"github.com/mezaam/mezaam/workers/common"
)

// --- Fixtures --------------------------------------------------------------

func grantFor(t *testing.T, ch common.Channel, dts ...common.DataType) *common.ConsentGrant {
	t.Helper()
	return &common.ConsentGrant{
		ID:        "grant-test",
		UserID:    "user-test",
		Channel:   ch,
		DataTypes: dts,
		GrantedAt: time.Now(),
	}
}

func batch() *common.IngestBatch {
	return &common.IngestBatch{
		ID:             "batch-test",
		UserID:         "user-test",
		ConsentGrantID: "grant-test",
		Channel:        common.ChannelGmail,
		Status:         common.IngestRunning,
		StartedAt:      time.Now(),
	}
}

// fakeSource pages through a fixed slice of messages.
type fakeSource struct {
	pages [][]RawMessage
	calls int
}

func (f *fakeSource) FetchBatch(
	_ context.Context,
	_ []string,
	_ int,
	cursor string,
) ([]RawMessage, string, error) {
	var idx int
	if cursor == "" {
		idx = 0
	} else {
		// Very simple cursor: string representation of page index.
		_, err := fmtSscanfInt(cursor, &idx)
		if err != nil {
			return nil, "", errors.New("bad cursor")
		}
	}
	f.calls++
	if idx >= len(f.pages) {
		return nil, "", nil
	}
	msgs := f.pages[idx]
	next := ""
	if idx+1 < len(f.pages) {
		next = fmtSprintInt(idx + 1)
	}
	return msgs, next, nil
}

// Small helpers to avoid pulling in fmt just for an int sscanf.
func fmtSscanfInt(s string, into *int) (int, error) {
	n := 0
	for i := 0; i < len(s); i++ {
		c := s[i]
		if c < '0' || c > '9' {
			return 0, errors.New("not a number")
		}
		n = n*10 + int(c-'0')
	}
	*into = n
	return 1, nil
}

func fmtSprintInt(n int) string {
	if n == 0 {
		return "0"
	}
	var digits []byte
	for n > 0 {
		digits = append([]byte{byte(n%10) + '0'}, digits...)
		n /= 10
	}
	return string(digits)
}

// --- Tests -----------------------------------------------------------------

func TestRunRefusesEmptyLabelFilter(t *testing.T) {
	cfg := DefaultConfig() // no LabelFilter
	w := &Worker{
		Cfg:    cfg,
		Grant:  grantFor(t, common.ChannelGmail, common.DataTypeSubjectMetadata),
		Batch:  batch(),
		Source: &fakeSource{},
	}
	err := w.Run(context.Background())
	if err == nil {
		t.Fatal("expected error for empty label filter")
	}
	if !strings.Contains(err.Error(), "label filter") {
		t.Errorf("error should mention label filter, got %q", err.Error())
	}
}

func TestRunRefusesWithoutConsent(t *testing.T) {
	cfg := DefaultConfig()
	cfg.LabelFilter = []string{"family"}
	w := &Worker{
		Cfg:    cfg,
		Grant:  grantFor(t, common.ChannelGmail), // no data types
		Batch:  batch(),
		Source: &fakeSource{},
	}
	err := w.Run(context.Background())
	if err == nil {
		t.Fatal("expected consent error")
	}
	if !strings.Contains(err.Error(), "consent:") {
		t.Errorf("expected 'consent:' prefix, got %q", err.Error())
	}
}

func TestRunRefusesMismatchedChannel(t *testing.T) {
	cfg := DefaultConfig()
	cfg.LabelFilter = []string{"family"}
	w := &Worker{
		Cfg:    cfg,
		Grant:  grantFor(t, common.ChannelWAExport, common.DataTypeSubjectMetadata),
		Batch:  batch(),
		Source: &fakeSource{},
	}
	err := w.Run(context.Background())
	if err == nil {
		t.Fatal("expected channel-mismatch error")
	}
	if !strings.Contains(err.Error(), "expected gmail") {
		t.Errorf("error should mention channel mismatch, got %q", err.Error())
	}
}

func TestRunExtractsMetadataFromFakeSource(t *testing.T) {
	cfg := DefaultConfig()
	cfg.LabelFilter = []string{"family", "Label_42"}

	src := &fakeSource{
		pages: [][]RawMessage{
			{
				{
					ID:           "m1",
					InternalDate: 1_700_000_000_000, // ms
					LabelIDs:     []string{"Label_42", "INBOX"},
					Headers: map[string]string{
						"from":    "Kemi <kemi@example.com>",
						"to":      "me@example.com",
						"cc":      "",
						"subject": "dinner Sunday?",
					},
				},
				{
					ID:           "m2",
					InternalDate: 1_700_000_500_000,
					LabelIDs:     []string{"family"},
					Headers: map[string]string{
						"from":    "dad@example.com",
						"to":      "me@example.com, aunt@example.com",
						"subject": "",
					},
				},
			},
		},
	}

	var emitted []MetadataEnvelope
	w := &Worker{
		Cfg:    cfg,
		Grant:  grantFor(t, common.ChannelGmail, common.DataTypeSubjectMetadata),
		Batch:  batch(),
		Source: src,
		Emit: func(_ context.Context, env MetadataEnvelope) error {
			emitted = append(emitted, env)
			return nil
		},
	}
	if err := w.Run(context.Background()); err != nil {
		t.Fatalf("run: %v", err)
	}
	if len(emitted) != 2 {
		t.Fatalf("want 2 emitted, got %d", len(emitted))
	}
	if emitted[0].SubjectRaw != "dinner Sunday?" {
		t.Errorf("unexpected subject: %q", emitted[0].SubjectRaw)
	}
	if emitted[0].ReceivedAtUnix != 1_700_000_000 {
		t.Errorf("timestamp not normalized ms->s: %d", emitted[0].ReceivedAtUnix)
	}
	if len(emitted[0].MatchedLabels) == 0 || emitted[0].MatchedLabels[0] != "Label_42" {
		t.Errorf("expected Label_42 matched, got %v", emitted[0].MatchedLabels)
	}
	// m2 has two "to" addresses + a from → 3 participants.
	if len(emitted[1].ParticipantsRaw) != 3 {
		t.Errorf("want 3 participants, got %v", emitted[1].ParticipantsRaw)
	}
}

func TestExtractRejectsMissingFrom(t *testing.T) {
	m := &RawMessage{
		ID:           "m",
		InternalDate: 1_700_000_000,
		Headers:      map[string]string{"subject": "oops"},
	}
	if _, err := Extract(m); err == nil {
		t.Fatal("expected error for missing 'from'")
	}
}

func TestExtractRejectsMissingDate(t *testing.T) {
	m := &RawMessage{
		ID:      "m",
		Headers: map[string]string{"from": "a@b"},
	}
	if _, err := Extract(m); err == nil {
		t.Fatal("expected error for missing date")
	}
}

func TestExtractDedupesParticipants(t *testing.T) {
	m := &RawMessage{
		ID:           "m",
		InternalDate: 1_700_000_000,
		Headers: map[string]string{
			"from": "Alice <alice@x>",
			"to":   "alice@x, Bob <bob@y>, ALICE@X",
			"cc":   "bob@y",
		},
	}
	env, err := Extract(m)
	if err != nil {
		t.Fatal(err)
	}
	if len(env.ParticipantsRaw) != 2 {
		t.Errorf("want 2 unique participants, got %v", env.ParticipantsRaw)
	}
}

func TestRunBatchSizeCapStopsEarly(t *testing.T) {
	cfg := DefaultConfig()
	cfg.LabelFilter = []string{"x"}
	cfg.BatchSize = 1
	src := &fakeSource{
		pages: [][]RawMessage{
			{
				{
					ID: "a", InternalDate: 1_700_000_000,
					Headers: map[string]string{"from": "a@b"},
				},
				{
					ID: "b", InternalDate: 1_700_000_000,
					Headers: map[string]string{"from": "a@b"},
				},
			},
		},
	}
	n := 0
	w := &Worker{
		Cfg: cfg, Grant: grantFor(t, common.ChannelGmail, common.DataTypeSubjectMetadata),
		Batch: batch(), Source: src,
		Emit: func(_ context.Context, _ MetadataEnvelope) error { n++; return nil },
	}
	if err := w.Run(context.Background()); err != nil {
		t.Fatal(err)
	}
	if n != 1 {
		t.Errorf("batch cap should stop at 1, got %d", n)
	}
}
