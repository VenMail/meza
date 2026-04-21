package embedder

import (
	"strings"
	"testing"
	"time"
)

func TestValidateRejectsNoopPlan(t *testing.T) {
	p := &MigrationPlan{
		UserID:           "u",
		From:             "bge-small-en-v1.5",
		To:               "bge-small-en-v1.5",
		StartedAt:        time.Now(),
		ReEmbedPerMinute: 30,
	}
	err := p.Validate()
	if err == nil {
		t.Fatal("expected validation error for same From/To")
	}
	if !strings.Contains(err.Error(), "no-op") {
		t.Errorf("expected 'no-op' in error, got %q", err.Error())
	}
}

func TestValidateOk(t *testing.T) {
	p := &MigrationPlan{
		UserID:           "u",
		From:             "bge-small-en-v1.5",
		To:               "bge-small-en-v2.0",
		StartedAt:        time.Now(),
		ReEmbedPerMinute: 30,
	}
	if err := p.Validate(); err != nil {
		t.Fatalf("unexpected: %v", err)
	}
	if !p.Active() {
		t.Error("unterminated plan should be active")
	}
	now := time.Now()
	p.CompletedAt = &now
	if p.Active() {
		t.Error("completed plan should not be active")
	}
}

func TestValidateFailsClosedOnMissingFields(t *testing.T) {
	cases := []*MigrationPlan{
		nil,
		{},
		{UserID: "u"},
		{UserID: "u", From: "a", To: "b"}, // missing ReEmbedPerMinute
	}
	for i, p := range cases {
		if err := p.Validate(); err == nil {
			t.Errorf("case %d: expected error, got nil", i)
		}
	}
}
