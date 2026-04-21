package waimport

import (
	"strings"
	"testing"
	"time"

	"github.com/mezaam/mezaam/workers/common"
)

const sampleExport = `[3/14/24, 09:15:03] Messages and calls are end-to-end encrypted.
[3/14/24, 09:15:04] Kemi: Hey, how are you?
[3/14/24, 09:16:00] Me: I'm good, just finished the book you recommended.
It was really moving.
[3/15/24, 10:02:00] Kemi: 🎉
`

func activeGrant(t *testing.T) *common.ConsentGrant {
	t.Helper()
	return &common.ConsentGrant{
		ID:        "g-wa",
		UserID:    "u-wa",
		Channel:   common.ChannelWAExport,
		DataTypes: []common.DataType{common.DataTypeThreadSummary},
		GrantedAt: time.Now(),
	}
}

func TestParseExtractsEventsAndSystemLines(t *testing.T) {
	var events []Event
	stats, err := Parse(strings.NewReader(sampleExport), activeGrant(t), func(e Event) error {
		events = append(events, e)
		return nil
	})
	if err != nil {
		t.Fatalf("parse: %v", err)
	}
	if stats.Events != 3 {
		t.Errorf("want 3 events, got %d", stats.Events)
	}
	if stats.SystemLines != 1 {
		t.Errorf("want 1 system line, got %d", stats.SystemLines)
	}
	// The continuation "It was really moving." should be part of event #2.
	if events[1].Body == "" || !strings.Contains(events[1].Body, "really moving") {
		t.Errorf("continuation not attached: body=%q", events[1].Body)
	}
}

func TestParseRefusesWithoutConsent(t *testing.T) {
	g := activeGrant(t)
	g.DataTypes = nil // no allowed types
	_, err := Parse(strings.NewReader(sampleExport), g, nil)
	if err == nil {
		t.Fatal("expected consent error")
	}
	if !strings.Contains(err.Error(), "consent:") {
		t.Errorf("expected 'consent:' prefix, got %q", err.Error())
	}
}

func TestParseRefusesWrongChannel(t *testing.T) {
	g := activeGrant(t)
	g.Channel = common.ChannelGmail
	_, err := Parse(strings.NewReader(sampleExport), g, nil)
	if err == nil {
		t.Fatal("expected channel mismatch error")
	}
}

func TestParseHandlesEmptyInput(t *testing.T) {
	stats, err := Parse(strings.NewReader(""), activeGrant(t), func(Event) error { return nil })
	if err != nil {
		t.Fatalf("empty input should be ok, got %v", err)
	}
	if stats.Events != 0 || stats.SystemLines != 0 {
		t.Errorf("empty input should produce zero events, got %+v", stats)
	}
}
