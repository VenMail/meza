import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/api/dto.dart';

void main() {
  group('Draft.fromJson', () {
    test('accepts tuple-struct uuid wrapping', () {
      final j = <String, dynamic>{
        'id': {'0': '11111111-1111-1111-1111-111111111111'},
        'user': {'0': 'aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa'},
        'person': {'0': 'bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb'},
        'consent_grant': {'0': 'cccccccc-cccc-cccc-cccc-cccccccccccc'},
        'status': 'pending_review',
        'body': 'hi there',
        'first_contact': true,
        'created_at_unix': 1700000000,
        'finished_at_unix': null,
        'error': null,
      };
      final d = Draft.fromJson(j);
      expect(d.id, '11111111-1111-1111-1111-111111111111');
      expect(d.userId, 'aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa');
      expect(d.status, DraftStatus.pendingReview);
      expect(d.firstContact, true);
    });

    test('accepts plain-string uuid wrapping', () {
      final j = <String, dynamic>{
        'id': '11111111-1111-1111-1111-111111111111',
        'user': 'aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa',
        'person': 'bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb',
        'consent_grant': 'cccccccc-cccc-cccc-cccc-cccccccccccc',
        'status': 'approved',
        'body': 'x',
        'first_contact': false,
        'created_at_unix': 1,
        'finished_at_unix': null,
        'error': null,
      };
      final d = Draft.fromJson(j);
      expect(d.status, DraftStatus.approved);
    });
  });

  group('DraftStatus wire', () {
    test('every variant round-trips', () {
      for (final s in DraftStatus.values) {
        expect(DraftStatus.fromWire(s.toWire()), s);
      }
    });
    test('terminal flags match the Rust semantics', () {
      expect(DraftStatus.sent.isTerminal, true);
      expect(DraftStatus.discarded.isTerminal, true);
      expect(DraftStatus.failed.isTerminal, true);
      expect(DraftStatus.pendingReview.isTerminal, false);
      expect(DraftStatus.approved.isTerminal, false);
    });
    test('unknown status throws', () {
      expect(() => DraftStatus.fromWire('???'), throwsStateError);
    });
  });

  group('CheckinPlan', () {
    test('parses silent plan', () {
      final p = CheckinPlan.fromJson(<String, dynamic>{
        'opener': 'user_leads',
        'target_duration_secs': 0,
        'open_mic_after_opener': true,
      });
      expect(p.isSilent, true);
    });
    test('non-silent plan has duration', () {
      final p = CheckinPlan.fromJson(<String, dynamic>{
        'opener': 'gentle_hello',
        'target_duration_secs': 45,
        'open_mic_after_opener': true,
      });
      expect(p.isSilent, false);
      expect(p.targetDurationSecs, 45);
    });
  });

  group('ClosenessScore', () {
    test('round-trips through toJson/fromJson', () {
      final s = ClosenessScore.fromJson(<String, dynamic>{
        'value': 0.82,
        'recency': 0.9,
        'depth': 0.8,
        'reciprocity': 1.0,
        'consistency': 0.7,
      });
      final back = ClosenessScore.fromJson(s.toJson());
      expect(back.value, closeTo(0.82, 1e-6));
    });
  });
}
