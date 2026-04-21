package waimport

import (
	"bufio"
	"errors"
	"fmt"
	"io"
	"regexp"
	"strings"
	"time"

	"github.com/mezaam/mezaam/workers/common"
)

// Event is a single parsed line from a WhatsApp export. It contains only
// the coarse shape (time + author handle + body); the body still needs to
// go through the on-device redaction pipeline before becoming a memory.
type Event struct {
	// WhatsApp uses many locale-dependent datetime formats. We keep the
	// raw string so downstream code can decide how to normalize.
	TimestampRaw string
	Timestamp    time.Time // zero if not parsed
	// Author handle as it appears in the export (e.g. "Kemi").
	Author string
	// Unredacted body. MUST pass through the redaction pipeline before
	// any storage. Parser itself performs no redaction.
	Body string
	// System messages (e.g. "Messages and calls are end-to-end encrypted")
	// are flagged so they can be skipped or counted separately.
	IsSystem bool
}

// Stats is the parse-time summary surfaced to the UI.
type Stats struct {
	Lines       int
	Events      int
	SystemLines int
	FirstTime   time.Time
	LastTime    time.Time
}

// lineRe matches the canonical WhatsApp export line format. WhatsApp has
// many locale variants; this covers the two most common shapes:
//
//	[M/D/YY, HH:MM:SS] Author: body
//	M/D/YY, HH:MM - Author: body
//
// Messages that don't match are treated as continuations of the previous
// event.
var lineRe = regexp.MustCompile(
	`^\[?(\d{1,2}[/\-.]\d{1,2}[/\-.]\d{2,4}),?\s+(\d{1,2}:\d{2}(?::\d{2})?(?:\s*[AaPp][Mm])?)\]?\s*[-–]?\s*([^:]{1,80}):\s?(.*)$`,
)

// systemLineRe matches timestamped lines that lack an "Author:" prefix —
// typically WhatsApp system notices ("Messages and calls are end-to-end
// encrypted", "You were added", etc.). These are recognized events; they
// just don't have an author.
var systemLineRe = regexp.MustCompile(
	`^\[?(\d{1,2}[/\-.]\d{1,2}[/\-.]\d{2,4}),?\s+(\d{1,2}:\d{2}(?::\d{2})?(?:\s*[AaPp][Mm])?)\]?\s*[-–]?\s*(.*)$`,
)

// Parse consumes a WhatsApp export stream and produces a sequence of
// Events under a consent grant. Streaming on purpose: exports can be
// large, and nothing should be held in memory longer than necessary. An
// emit function is used so the caller can decide what to do per-event.
//
// The grant MUST allow DataTypeThreadSummary. This parser is the ONLY
// place a WhatsApp body briefly exists in server-side memory, and it does
// so only long enough to hand off to the client's redaction pipeline.
// A production deployment runs this parser on-device; the server-side
// entry point exists for tests and for the case where the user uploads
// via the web companion.
func Parse(r io.Reader, grant *common.ConsentGrant, emit func(Event) error) (Stats, error) {
	var stats Stats
	if grant == nil {
		return stats, errors.New("waimport: nil consent grant")
	}
	if grant.Channel != common.ChannelWAExport {
		return stats, fmt.Errorf(
			"waimport: grant channel is %q, expected wa_export", grant.Channel)
	}
	if err := grant.RequireAllows(common.DataTypeThreadSummary); err != nil {
		return stats, fmt.Errorf("waimport: %w", err)
	}

	sc := bufio.NewScanner(r)
	// WA export lines can be long; bump buffer to 1 MB.
	sc.Buffer(make([]byte, 0, 64*1024), 1<<20)

	var pending *Event
	for sc.Scan() {
		stats.Lines++
		line := sc.Text()

		// Try the canonical "[ts] Author: body" shape first.
		if m := lineRe.FindStringSubmatch(line); m != nil {
			if pending != nil {
				if err := flush(pending, &stats, emit); err != nil {
					return stats, err
				}
			}
			e := Event{
				TimestampRaw: m[1] + " " + m[2],
				Author:       strings.TrimSpace(m[3]),
				Body:         m[4],
			}
			if looksLikeSystemMessage(e.Body, e.Author) {
				e.IsSystem = true
			}
			if ts, ok := parseTimestamp(e.TimestampRaw); ok {
				e.Timestamp = ts
			}
			pending = &e
			continue
		}

		// Fall back to "[ts] body-without-author" — typically a WA system
		// notice (E2EE banner, "added", "left", subject change, etc.).
		// To avoid false positives we accept this shape ONLY when the body
		// actually looks like a known system marker; otherwise the line is
		// a continuation of the previous event.
		if m := systemLineRe.FindStringSubmatch(line); m != nil {
			body := strings.TrimSpace(m[3])
			if looksLikeSystemMessage(body, "") {
				if pending != nil {
					if err := flush(pending, &stats, emit); err != nil {
						return stats, err
					}
				}
				e := Event{
					TimestampRaw: m[1] + " " + m[2],
					Author:       "",
					Body:         body,
					IsSystem:     true,
				}
				if ts, ok := parseTimestamp(e.TimestampRaw); ok {
					e.Timestamp = ts
				}
				pending = &e
				continue
			}
		}

		// Continuation line for the previous event.
		if pending != nil {
			pending.Body += "\n" + line
		}
	}
	if err := sc.Err(); err != nil {
		return stats, fmt.Errorf("waimport: scan: %w", err)
	}
	if pending != nil {
		if err := flush(pending, &stats, emit); err != nil {
			return stats, err
		}
	}
	return stats, nil
}

func flush(e *Event, stats *Stats, emit func(Event) error) error {
	if e.IsSystem {
		stats.SystemLines++
	} else {
		stats.Events++
	}
	if !e.Timestamp.IsZero() {
		if stats.FirstTime.IsZero() || e.Timestamp.Before(stats.FirstTime) {
			stats.FirstTime = e.Timestamp
		}
		if e.Timestamp.After(stats.LastTime) {
			stats.LastTime = e.Timestamp
		}
	}
	// System lines are counted but NOT emitted: the downstream pipeline
	// is for real messages only. System notices (E2EE banner, "added",
	// subject change) carry no value for the memory spine.
	if emit != nil && !e.IsSystem {
		return emit(*e)
	}
	return nil
}

var systemMarkers = []string{
	"Messages and calls are end-to-end encrypted",
	"changed the subject",
	"joined using this group's invite link",
	"added",
	"removed",
	"left",
}

func looksLikeSystemMessage(body, author string) bool {
	if author == "" {
		return true
	}
	for _, m := range systemMarkers {
		if strings.Contains(body, m) {
			return true
		}
	}
	return false
}

// parseTimestamp is best-effort over common WA locales. Failure to parse
// does not fail the event — we keep the raw form for the client.
func parseTimestamp(s string) (time.Time, bool) {
	formats := []string{
		"1/2/06 15:04",
		"1/2/06 15:04:05",
		"1/2/06 3:04 PM",
		"1/2/06 3:04:05 PM",
		"1/2/2006 15:04",
		"1/2/2006 15:04:05",
		"02/01/2006 15:04",
		"02/01/2006, 15:04",
		"2006-01-02 15:04",
	}
	for _, f := range formats {
		if t, err := time.Parse(f, s); err == nil {
			return t, true
		}
	}
	return time.Time{}, false
}
