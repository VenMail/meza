/// On-device PII redaction — first pass (regex-based, Presidio-shaped).
///
/// Per [ADR 0010](../../docs/adr/0010-ondevice-pii-redaction.md), the
/// production pipeline is two-pass:
///
///   1. **Pattern pass** — regex + checksum where applicable.
///   2. **NER pass** — a small quantized BERT that catches names
///      patterns miss.
///
/// This module ships Pass 1 only. Pass 2 lands with the bundled model
/// via `flutter_rust_bridge` — the trait is declared server-side in
/// `core/memory/src/redaction.rs` and the bundle lives on-device.
///
/// Every [redact] output carries a [RedactionSpan] list so the UI can
/// explain *what* was redacted without uploading the plaintext span
/// back to the server (see brief §10: "forget is first-class, and the
/// user sees what we saw").
library;

/// A region of the plaintext that was redacted.
class RedactionSpan {
  const RedactionSpan({
    required this.start,
    required this.end,
    required this.category,
  });

  /// UTF-16 code-unit index, inclusive.
  final int start;

  /// UTF-16 code-unit index, exclusive.
  final int end;

  /// Category label the UI can render: `email`, `phone`, `url`, `credit_card`,
  /// `ssn`, `ip`, `iban`.
  final String category;

  @override
  String toString() => 'RedactionSpan($start..$end, $category)';
}

/// Redaction outcome — safe to forward to embedding + encryption.
class RedactionResult {
  const RedactionResult({required this.redacted, required this.spans});

  /// The plaintext with detected spans replaced by a `⟨category⟩` token.
  /// This is what the embedder operates on. It NEVER crosses the wire —
  /// the wire carries only the encrypted-original and the embedding of
  /// the redacted form.
  final String redacted;

  /// Spans kept on-device so the UI can offer a "show me what was
  /// redacted" affordance.
  final List<RedactionSpan> spans;

  bool get hadAny => spans.isNotEmpty;
}

/// Regex library. Conservative — false positives beat false negatives.
class _Patterns {
  // Email: RFC 5321-ish without being too pedantic.
  static final email = RegExp(
    r"[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}",
  );

  // Phone numbers: E.164-ish + common local formats. Accepts + optional
  // country, 9–15 digits with spaces/dashes/parens.
  static final phone = RegExp(
    r"(?<!\d)(?:\+?\d[\d\-\s().]{8,14}\d)(?!\d)",
  );

  // URLs: http(s):// + domain + optional path. We do NOT redact bare
  // domains to avoid over-eating text like "We went to park.com." —
  // requires scheme.
  static final url = RegExp(
    r"https?://[^\s<>()]+",
    caseSensitive: false,
  );

  // Credit card numbers: 13–19 digits, optional separators. We require
  // a Luhn check before counting a match, done in [redact].
  static final cardCandidate = RegExp(
    r"(?<!\d)(?:\d[ \-]?){13,19}(?!\d)",
  );

  // US SSN shape. We narrow geography as support grows.
  static final ssn = RegExp(
    r"(?<!\d)\d{3}-\d{2}-\d{4}(?!\d)",
  );

  // IPv4 addresses.
  static final ipv4 = RegExp(
    r"(?<!\d)(?:\d{1,3}\.){3}\d{1,3}(?!\d)",
  );

  // IBANs. Coarse: 2 letters + 2 digits + 11..30 alphanumerics.
  static final iban = RegExp(
    r"\b[A-Z]{2}\d{2}[A-Z0-9]{11,30}\b",
  );
}

/// Redact PII from [text]. Returns the replacement string + spans.
///
/// Spans are sorted + non-overlapping in the output. When two patterns
/// fire on the same region, the earlier-starting one wins; on ties the
/// longer one wins.
RedactionResult redact(String text) {
  final hits = <RedactionSpan>[];
  void collect(RegExp r, String label, {bool Function(String)? filter}) {
    for (final m in r.allMatches(text)) {
      final s = m.group(0)!;
      if (filter != null && !filter(s)) continue;
      hits.add(RedactionSpan(start: m.start, end: m.end, category: label));
    }
  }

  // Order matters on ties — more-specific shapes first so the tie-
  // breaker picks them over broader phone-ish matches.
  collect(_Patterns.email, 'email');
  collect(_Patterns.ssn, 'ssn');
  collect(_Patterns.cardCandidate, 'credit_card', filter: _luhnOk);
  collect(_Patterns.iban, 'iban');
  collect(_Patterns.url, 'url');
  collect(_Patterns.ipv4, 'ip');
  // Phone goes last — it's the broadest pattern. We also require
  // ≥10 real digits so SSN-shaped strings don't get eaten here.
  collect(
    _Patterns.phone,
    'phone',
    filter: (s) => s.replaceAll(RegExp(r'[^0-9]'), '').length >= 10,
  );

  // Sort, then drop overlaps (earlier-start / longer wins).
  hits.sort((a, b) {
    if (a.start != b.start) return a.start.compareTo(b.start);
    return (b.end - b.start).compareTo(a.end - a.start);
  });
  final merged = <RedactionSpan>[];
  int frontier = -1;
  for (final h in hits) {
    if (h.start < frontier) continue; // overlaps with an accepted span
    merged.add(h);
    frontier = h.end;
  }

  // Rebuild the redacted string.
  final buf = StringBuffer();
  int cursor = 0;
  for (final s in merged) {
    buf.write(text.substring(cursor, s.start));
    buf.write('⟨${s.category}⟩');
    cursor = s.end;
  }
  buf.write(text.substring(cursor));

  return RedactionResult(redacted: buf.toString(), spans: merged);
}

/// Luhn mod-10 check for credit-card candidates. Strips spaces / dashes
/// before computing.
bool _luhnOk(String raw) {
  final digits = raw.replaceAll(RegExp(r"[^0-9]"), '');
  if (digits.length < 13 || digits.length > 19) return false;
  int sum = 0;
  bool dbl = false;
  for (int i = digits.length - 1; i >= 0; i--) {
    int d = digits.codeUnitAt(i) - 0x30;
    if (d < 0 || d > 9) return false;
    if (dbl) {
      d *= 2;
      if (d > 9) d -= 9;
    }
    sum += d;
    dbl = !dbl;
  }
  return sum % 10 == 0;
}
