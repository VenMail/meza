import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/api/dto.dart';
import 'package:mezaam/api/gateway_client.dart';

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

  group('GatewayUnderstandingEntity', () {
    test('parses durable relationship-memory rows', () {
      final entity = GatewayUnderstandingEntity.fromJson(<String, dynamic>{
        'id': 'fact_1',
        'entity_type': 'memory_fact',
        'subject_key': 'rel_hash',
        'title': 'note',
        'body': 'Prefers concise replies.',
        'attributes_json': <String, dynamic>{'label': 'note'},
        'source_message_id': 'm1',
        'source_thread_id': 't1',
        'citations': <Map<String, dynamic>>[
          <String, dynamic>{'message_id': 'm1'}
        ],
        'provenance_json': <String, dynamic>{'source': 'test'},
        'confidence': 0.91,
        'status': 'active',
        'created_at_unix': 100,
        'updated_at_unix': 120,
        'last_seen_unix': 120,
      });

      expect(entity.id, 'fact_1');
      expect(entity.attributesJson['label'], 'note');
      expect(entity.citations.single['message_id'], 'm1');
      expect(entity.updatedAt.millisecondsSinceEpoch, 120000);
    });
  });

  group('GatewayUnderstandingCorrection', () {
    test('parses correction history rows', () {
      final correction =
          GatewayUnderstandingCorrection.fromJson(<String, dynamic>{
        'id': 'corr_1',
        'entity_id': 'fact_1',
        'correction_type': 'edit',
        'before_json': <String, dynamic>{'body': 'Old fact'},
        'after_json': <String, dynamic>{'body': 'New fact'},
        'note': 'user clarified',
        'created_at_unix': 130,
      });

      expect(correction.id, 'corr_1');
      expect(correction.entityId, 'fact_1');
      expect(correction.beforeJson['body'], 'Old fact');
      expect(correction.afterJson['body'], 'New fact');
      expect(correction.createdAt.millisecondsSinceEpoch, 130000);
    });
  });
}
