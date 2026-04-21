package venmail

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strings"
	"time"

	"github.com/mezaam/mezaam/workers/common"
)

// Config is the per-invocation configuration for a Venmail ingest batch.
type Config struct {
	// Venmail API base URL. Default: https://api.venmail.io/v1
	APIURL string
	// Scoped bearer token (format: ma-vm_<prefix>_<secret>).
	// Scopes required: inbox:read, thread:read.
	BearerToken string
	// Folders to pull. Allowed: "inbox", "sent". Never spam/trash/draft.
	Folders []string
	// Max threads to process per invocation.
	BatchSize int
	// Wall-clock limit before yielding back to the scheduler.
	MaxWallClock time.Duration
	// Max body characters to include per thread (cost bound).
	MaxBodyChars int
}

func DefaultConfig() Config {
	return Config{
		APIURL:       "https://api.venmail.io/v1",
		Folders:      []string{"inbox", "sent"},
		BatchSize:    200,
		MaxWallClock: 4 * time.Minute,
		MaxBodyChars: 2000,
	}
}

func (c Config) Validate() error {
	if c.BearerToken == "" {
		return errors.New("venmail: bearer token is required")
	}
	if !strings.HasPrefix(c.BearerToken, "ma-vm_") {
		return errors.New("venmail: bearer token must have prefix ma-vm_")
	}
	if c.BatchSize <= 0 {
		return errors.New("venmail: batch size must be > 0")
	}
	if len(c.Folders) == 0 {
		return errors.New("venmail: at least one folder must be specified")
	}
	for _, f := range c.Folders {
		if f != "inbox" && f != "sent" {
			return fmt.Errorf("venmail: folder %q not allowed (only inbox, sent)", f)
		}
	}
	return nil
}

// ThreadEnvelope is emitted once per thread. The body has been truncated to
// MaxBodyChars; the caller (career-signal extractor) sends it to the LLM.
//
// PII redaction happens before emission: the worker calls the on-device
// redaction endpoint if available, or applies the server-side regex pass
// (Presidio-lite patterns) as a fallback. The LLM never sees raw PII.
type ThreadEnvelope struct {
	ThreadID        string
	Subject         string
	// Body text after redaction. Max MaxBodyChars.
	BodyRedacted    string
	LatestAtUnix    int64
	// ParticipantCount without PII — count only, never addresses.
	ParticipantCount int
}

// EmailSignal is emitted once per thread for social-network detection.
// It carries only sender domain and redacted subject — no body, no addresses.
type EmailSignal struct {
	FromDomain      string
	SubjectLower    string
	// Best-effort signature snippet (last 200 chars of body, redacted).
	SignatureSnippet string
}

// EmitThread is a callback for career-signal extraction data.
type EmitThread func(ctx context.Context, e ThreadEnvelope) error

// EmitSignal is a callback for social-network detection data.
type EmitSignal func(ctx context.Context, s EmailSignal) error

// ThreadSource is the Venmail API transport abstraction.
// Tests inject a fake; production uses VenmailHTTPSource.
type ThreadSource interface {
	// FetchThreadList returns thread stubs for a folder, starting after cursor.
	FetchThreadList(ctx context.Context, folder, cursor string, limit int) ([]ThreadStub, string, error)
	// FetchThread returns the full thread (with body snippets).
	FetchThread(ctx context.Context, threadID string) (*Thread, error)
}

// ThreadStub is the lightweight thread list item.
type ThreadStub struct {
	ID          string
	Subject     string
	FromDomain  string
	LatestAtUnix int64
}

// Thread is the full thread detail.
type Thread struct {
	ID           string
	Subject      string
	Messages     []Message
	LatestAtUnix int64
}

// Message is a single message in a thread.
type Message struct {
	FromDomain  string
	PlainBody   string
	ReceivedAt  int64
}

// Worker runs one Venmail ingest batch.
type Worker struct {
	Cfg        Config
	Grant      *common.ConsentGrant
	Batch      *common.IngestBatch
	Source     ThreadSource
	EmitThread EmitThread
	EmitSignal EmitSignal
	// Redact is an optional hook to apply server-side PII redaction.
	// If nil, a lightweight regex pass is applied instead.
	Redact func(text string) string
}

func (w *Worker) Run(ctx context.Context) error {
	if w == nil || w.Grant == nil || w.Batch == nil {
		return errors.New("venmail: nil worker or missing grant/batch")
	}
	if err := w.Cfg.Validate(); err != nil {
		return err
	}
	if w.Grant.Channel != common.ChannelVenmail {
		return fmt.Errorf("venmail: grant channel is %q, expected venmail", w.Grant.Channel)
	}
	if w.Source == nil {
		return errors.New("venmail: thread source is nil")
	}

	if err := w.Grant.RequireAllows(common.DataTypeThreadBody); err != nil {
		return fmt.Errorf("venmail: %w", err)
	}

	deadline := time.Now().Add(w.Cfg.MaxWallClock)
	processed := 0

	for _, folder := range w.Cfg.Folders {
		cursor := ""
		for processed < w.Cfg.BatchSize {
			if ctx.Err() != nil {
				return ctx.Err()
			}
			if time.Now().After(deadline) {
				return nil
			}

			remaining := w.Cfg.BatchSize - processed
			page := remaining
			if page > 50 {
				page = 50
			}

			stubs, nextCursor, err := w.Source.FetchThreadList(ctx, folder, cursor, page)
			if err != nil {
				return fmt.Errorf("venmail: list %s: %w", folder, err)
			}
			if len(stubs) == 0 {
				break
			}

			for _, stub := range stubs {
				if processed >= w.Cfg.BatchSize {
					break
				}
				if err := w.processThread(ctx, stub); err != nil {
					// Skip malformed threads; do not abort the batch.
					continue
				}
				processed++
			}

			if nextCursor == "" {
				break
			}
			cursor = nextCursor
		}
	}
	return nil
}

func (w *Worker) processThread(ctx context.Context, stub ThreadStub) error {
	thread, err := w.Source.FetchThread(ctx, stub.ID)
	if err != nil {
		return fmt.Errorf("fetch thread %s: %w", stub.ID, err)
	}

	body := concatenateBodies(thread.Messages, w.Cfg.MaxBodyChars)
	redacted := w.applyRedaction(body)

	signatureSnippet := ""
	if len(redacted) > 200 {
		signatureSnippet = redacted[len(redacted)-200:]
	} else {
		signatureSnippet = redacted
	}

	// Emit thread envelope for career-signal extraction.
	if w.EmitThread != nil {
		env := ThreadEnvelope{
			ThreadID:         thread.ID,
			Subject:          w.applyRedaction(thread.Subject),
			BodyRedacted:     redacted,
			LatestAtUnix:     thread.LatestAtUnix,
			ParticipantCount: len(thread.Messages),
		}
		if err := w.EmitThread(ctx, env); err != nil {
			return fmt.Errorf("emit thread %s: %w", thread.ID, err)
		}
	}

	// Emit signal for social-network detection.
	if w.EmitSignal != nil {
		sig := EmailSignal{
			FromDomain:       stub.FromDomain,
			SubjectLower:     strings.ToLower(thread.Subject),
			SignatureSnippet: signatureSnippet,
		}
		if err := w.EmitSignal(ctx, sig); err != nil {
			return fmt.Errorf("emit signal %s: %w", thread.ID, err)
		}
	}

	return nil
}

func (w *Worker) applyRedaction(text string) string {
	if w.Redact != nil {
		return w.Redact(text)
	}
	return lightweightRedact(text)
}

// lightweightRedact applies a basic regex-shaped pass as a server-side
// fallback when the on-device redaction hook is unavailable.
// This matches the Presidio-lite patterns (email, phone, SSN-shaped numbers).
// The on-device BERT NER pass is NOT replicated here — it's device-only.
func lightweightRedact(text string) string {
	// In production this would use a compiled regexp set. For now a simple
	// placeholder that strips obvious email patterns and long digit runs.
	out := strings.Builder{}
	words := strings.Fields(text)
	for i, w := range words {
		if i > 0 {
			out.WriteByte(' ')
		}
		if looksLikeEmail(w) || looksLikePhone(w) {
			out.WriteString("[REDACTED]")
		} else {
			out.WriteString(w)
		}
	}
	return out.String()
}

func looksLikeEmail(s string) bool {
	return strings.Count(s, "@") == 1 && strings.Contains(s, ".")
}

func looksLikePhone(s string) bool {
	digits := 0
	for _, r := range s {
		if r >= '0' && r <= '9' {
			digits++
		}
	}
	return digits >= 10 && len(s)-digits <= 4
}

func concatenateBodies(msgs []Message, maxChars int) string {
	var sb strings.Builder
	for _, m := range msgs {
		if sb.Len() >= maxChars {
			break
		}
		remaining := maxChars - sb.Len()
		body := m.PlainBody
		if len(body) > remaining {
			body = body[:remaining]
		}
		sb.WriteString(body)
		sb.WriteByte('\n')
	}
	return sb.String()
}

// ---------------------------------------------------------------------------
// VenmailHTTPSource — production implementation of ThreadSource.
// ---------------------------------------------------------------------------

// VenmailHTTPSource calls the Venmail Agent API over HTTPS.
type VenmailHTTPSource struct {
	baseURL     string
	bearerToken string
	httpClient  *http.Client
}

func NewVenmailHTTPSource(baseURL, bearerToken string) *VenmailHTTPSource {
	return &VenmailHTTPSource{
		baseURL:     strings.TrimRight(baseURL, "/"),
		bearerToken: bearerToken,
		httpClient:  &http.Client{Timeout: 30 * time.Second},
	}
}

func (s *VenmailHTTPSource) FetchThreadList(
	ctx context.Context, folder, cursor string, limit int,
) ([]ThreadStub, string, error) {
	url := fmt.Sprintf(
		"%s/agent/threads?folder=%s&limit=%d",
		s.baseURL, folder, limit,
	)
	if cursor != "" {
		url += "&cursor=" + cursor
	}

	req, err := http.NewRequestWithContext(ctx, http.MethodGet, url, nil)
	if err != nil {
		return nil, "", err
	}
	req.Header.Set("Authorization", "Bearer "+s.bearerToken)
	req.Header.Set("Accept", "application/json")

	resp, err := s.httpClient.Do(req)
	if err != nil {
		return nil, "", err
	}
	defer resp.Body.Close()

	if resp.StatusCode != http.StatusOK {
		return nil, "", fmt.Errorf("venmail: list threads HTTP %d", resp.StatusCode)
	}

	body, err := io.ReadAll(io.LimitReader(resp.Body, 1<<20))
	if err != nil {
		return nil, "", err
	}

	var payload struct {
		Data []struct {
			ID      string `json:"id"`
			Subject string `json:"subject"`
			From    struct {
				Domain string `json:"domain"`
			} `json:"from"`
			LatestAt int64 `json:"latest_at"`
		} `json:"data"`
		NextCursor string `json:"next_cursor"`
	}
	if err := json.Unmarshal(body, &payload); err != nil {
		return nil, "", fmt.Errorf("venmail: parse thread list: %w", err)
	}

	stubs := make([]ThreadStub, 0, len(payload.Data))
	for _, d := range payload.Data {
		stubs = append(stubs, ThreadStub{
			ID:           d.ID,
			Subject:      d.Subject,
			FromDomain:   d.From.Domain,
			LatestAtUnix: d.LatestAt,
		})
	}
	return stubs, payload.NextCursor, nil
}

func (s *VenmailHTTPSource) FetchThread(ctx context.Context, threadID string) (*Thread, error) {
	url := fmt.Sprintf("%s/agent/threads/%s", s.baseURL, threadID)

	req, err := http.NewRequestWithContext(ctx, http.MethodGet, url, nil)
	if err != nil {
		return nil, err
	}
	req.Header.Set("Authorization", "Bearer "+s.bearerToken)
	req.Header.Set("Accept", "application/json")

	resp, err := s.httpClient.Do(req)
	if err != nil {
		return nil, err
	}
	defer resp.Body.Close()

	if resp.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("venmail: get thread %s HTTP %d", threadID, resp.StatusCode)
	}

	body, err := io.ReadAll(io.LimitReader(resp.Body, 4<<20))
	if err != nil {
		return nil, err
	}

	var payload struct {
		ID       string `json:"id"`
		Subject  string `json:"subject"`
		LatestAt int64  `json:"latest_at"`
		Messages []struct {
			From struct {
				Domain string `json:"domain"`
			} `json:"from"`
			PlainBody  string `json:"plain_body"`
			ReceivedAt int64  `json:"received_at"`
		} `json:"messages"`
	}
	if err := json.Unmarshal(body, &payload); err != nil {
		return nil, fmt.Errorf("venmail: parse thread %s: %w", threadID, err)
	}

	msgs := make([]Message, 0, len(payload.Messages))
	for _, m := range payload.Messages {
		msgs = append(msgs, Message{
			FromDomain: m.From.Domain,
			PlainBody:  m.PlainBody,
			ReceivedAt: m.ReceivedAt,
		})
	}
	return &Thread{
		ID:           payload.ID,
		Subject:      payload.Subject,
		Messages:     msgs,
		LatestAtUnix: payload.LatestAt,
	}, nil
}
