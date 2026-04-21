import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/privacy/redaction.dart';

void main() {
  group('redact', () {
    test('replaces email addresses with ⟨email⟩', () {
      final r = redact('ping me at alice@example.com sometime');
      expect(r.redacted, 'ping me at ⟨email⟩ sometime');
      expect(r.spans.single.category, 'email');
    });

    test('replaces phone numbers', () {
      final r = redact("her number is +1 (415) 555-0199 if you need it");
      expect(r.spans.single.category, 'phone');
      expect(r.redacted, contains('⟨phone⟩'));
      expect(r.redacted, isNot(contains('555')));
    });

    test('only replaces credit-card candidates that pass Luhn', () {
      // 4111 1111 1111 1111 is the canonical Luhn-valid Visa test number.
      final r1 = redact('card is 4111 1111 1111 1111');
      expect(r1.spans.any((s) => s.category == 'credit_card'), true);
      // 1234 5678 9012 3456 fails Luhn.
      final r2 = redact('ref is 1234 5678 9012 3456');
      expect(r2.spans.any((s) => s.category == 'credit_card'), false);
    });

    test('recognizes urls, ssns, and ipv4 addresses', () {
      final r = redact(
          'visit https://example.com, ssn 123-45-6789, ip 192.168.0.1');
      final cats = r.spans.map((s) => s.category).toSet();
      expect(cats, containsAll(['url', 'ssn', 'ip']));
    });

    test('plaintext without PII passes through unchanged', () {
      final r = redact('the flight was long but the view was beautiful');
      expect(r.redacted, 'the flight was long but the view was beautiful');
      expect(r.spans, isEmpty);
      expect(r.hadAny, false);
    });

    test('overlapping patterns resolve to the first-start longest span', () {
      // "http://x@example.com" would match both email and url; we must
      // pick ONE and the text must come out clean.
      final r = redact('see http://x@example.com');
      expect(r.redacted, isNot(contains('@')));
      expect(r.redacted, isNot(contains('http')));
    });

    test('empty input is a no-op', () {
      final r = redact('');
      expect(r.redacted, '');
      expect(r.spans, isEmpty);
    });
  });
}
