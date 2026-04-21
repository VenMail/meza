package photo

import (
	"strings"
	"testing"
	"time"

	"github.com/mezaam/mezaam/workers/common"
)

func photoGrant(t *testing.T, dts ...common.DataType) *common.ConsentGrant {
	t.Helper()
	return &common.ConsentGrant{
		ID:        "g-photo",
		UserID:    "u-photo",
		Channel:   common.ChannelPhotoLibrary,
		DataTypes: dts,
		GrantedAt: time.Now(),
	}
}

func TestIngestHappyPath(t *testing.T) {
	cfg := DefaultCoordinatorConfig()
	grant := photoGrant(t, common.DataTypeExif, common.DataTypeSceneTags)
	envelopes := []Envelope{
		{
			PhotoID:     "p1",
			TakenAtUnix: 1_700_000_000,
			SceneTagIDs: []string{"birthday"},
		},
		{
			PhotoID:        "p2",
			TakenAtUnix:    1_700_000_100,
			SceneTagIDs:    []string{"family_meal"},
			CoarseLocation: &CoarseLocation{GridX: 100, GridY: 200},
		},
	}
	var accepted []Envelope
	n, err := Ingest(cfg, grant, envelopes, func(e Envelope) error {
		accepted = append(accepted, e)
		return nil
	})
	if err != nil {
		t.Fatalf("ingest: %v", err)
	}
	if n != 2 || len(accepted) != 2 {
		t.Fatalf("expected 2 accepted, got n=%d len=%d", n, len(accepted))
	}
}

func TestIngestRefusesMissingConsent(t *testing.T) {
	cfg := DefaultCoordinatorConfig()
	// Missing SceneTags in the grant.
	grant := photoGrant(t, common.DataTypeExif)
	_, err := Ingest(cfg, grant, []Envelope{{PhotoID: "p", TakenAtUnix: 1}}, nil)
	if err == nil {
		t.Fatal("expected missing-consent error")
	}
	if !strings.Contains(err.Error(), "consent:") {
		t.Errorf("expected 'consent:' prefix, got %q", err.Error())
	}
}

func TestIngestRejectsDisallowedSceneTag(t *testing.T) {
	cfg := DefaultCoordinatorConfig()
	grant := photoGrant(t, common.DataTypeExif, common.DataTypeSceneTags)
	env := Envelope{
		PhotoID:     "p",
		TakenAtUnix: 1,
		SceneTagIDs: []string{"face_of_specific_person"}, // not in allowlist
	}
	_, err := Ingest(cfg, grant, []Envelope{env}, nil)
	if err == nil {
		t.Fatal("expected disallowed-tag error")
	}
	if !strings.Contains(err.Error(), "disallowed scene tag") {
		t.Errorf("unexpected message: %q", err.Error())
	}
}

func TestIngestEnforcesBatchCap(t *testing.T) {
	cfg := DefaultCoordinatorConfig()
	cfg.MaxEnvelopesPerBatch = 1
	grant := photoGrant(t, common.DataTypeExif, common.DataTypeSceneTags)
	envelopes := []Envelope{
		{PhotoID: "a", TakenAtUnix: 1},
		{PhotoID: "b", TakenAtUnix: 2},
	}
	_, err := Ingest(cfg, grant, envelopes, nil)
	if err == nil {
		t.Fatal("expected batch-cap error")
	}
}

func TestIngestRejectsMissingRequiredFields(t *testing.T) {
	cfg := DefaultCoordinatorConfig()
	grant := photoGrant(t, common.DataTypeExif, common.DataTypeSceneTags)
	_, err := Ingest(cfg, grant, []Envelope{{PhotoID: ""}}, nil)
	if err == nil {
		t.Fatal("expected missing PhotoID error")
	}
	_, err = Ingest(cfg, grant, []Envelope{{PhotoID: "x", TakenAtUnix: 0}}, nil)
	if err == nil {
		t.Fatal("expected missing TakenAtUnix error")
	}
}
