package common

import (
	"testing"
	"time"
)

func TestChannelValidation(t *testing.T) {
	valid := []Channel{ChannelGmail, ChannelWAExport, ChannelPhotoLibrary}
	for _, c := range valid {
		if !c.IsValid() {
			t.Errorf("expected %q to be valid", c)
		}
	}
	if Channel("").IsValid() {
		t.Error("empty channel should be invalid")
	}
	if Channel("telegram").IsValid() {
		t.Error("telegram must not be a valid channel (not in v1)")
	}
}

func TestConsentGrantAllows(t *testing.T) {
	g := &ConsentGrant{
		ID:        "grant-1",
		UserID:    "user-1",
		Channel:   ChannelGmail,
		DataTypes: []DataType{DataTypeSubjectMetadata, DataTypeThreadSummary},
		GrantedAt: time.Now(),
	}
	if !g.Allows(DataTypeSubjectMetadata) {
		t.Error("subject_metadata should be allowed")
	}
	if g.Allows(DataTypeExif) {
		t.Error("exif is not in the grant; must not be allowed")
	}

	// Revoke.
	now := time.Now()
	g.RevokedAt = &now
	if g.Allows(DataTypeSubjectMetadata) {
		t.Error("revoked grant must not allow anything")
	}
}

func TestConsentGrantRequireAllowsReturnsGreppableErrors(t *testing.T) {
	g := &ConsentGrant{
		ID:        "grant-x",
		UserID:    "user-x",
		Channel:   ChannelGmail,
		DataTypes: []DataType{DataTypeSubjectMetadata},
		GrantedAt: time.Now(),
	}
	if err := g.RequireAllows(DataTypeSubjectMetadata); err != nil {
		t.Fatalf("expected ok, got %v", err)
	}
	err := g.RequireAllows(DataTypeExif)
	if err == nil {
		t.Fatal("expected error for unauthorized data type")
	}
	// Error messages are part of the ops contract — searchable in logs.
	if !contains(err.Error(), "consent:") {
		t.Errorf("error should be prefixed with 'consent:', got %q", err.Error())
	}
}

func TestIngestStatusTerminal(t *testing.T) {
	if !IngestSucceeded.Terminal() {
		t.Error("succeeded is terminal")
	}
	if !IngestRevoked.Terminal() {
		t.Error("revoked is terminal")
	}
	if IngestRunning.Terminal() {
		t.Error("running is not terminal")
	}
}

func TestIngestBatchProgress(t *testing.T) {
	tot := int64(10)
	b := &IngestBatch{TotalItems: &tot, ProcessedItems: 5}
	if p := b.Progress(); p != 0.5 {
		t.Errorf("expected 0.5, got %v", p)
	}
	b.ProcessedItems = 20 // overcount
	if p := b.Progress(); p != 1.0 {
		t.Errorf("expected clamped 1.0, got %v", p)
	}
	b.TotalItems = nil
	if p := b.Progress(); p != 0.0 {
		t.Errorf("unknown total should be 0.0, got %v", p)
	}
}

func contains(haystack, needle string) bool {
	return len(haystack) >= len(needle) && indexOf(haystack, needle) >= 0
}

func indexOf(s, sub string) int {
	for i := 0; i+len(sub) <= len(s); i++ {
		if s[i:i+len(sub)] == sub {
			return i
		}
	}
	return -1
}
