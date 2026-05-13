import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/briefings/briefing_model.dart';

void main() {
  test('RecommendedAction parses optional ActionPlan contract', () {
    final action = RecommendedAction.fromJson(const {
      'kind': 'reply',
      'verb_label': 'Reply to Ada',
      'body_draft': 'Ada, got this.',
      'rationale': 'Close contact with an open ask.',
      'confidence': 'high',
      'action_plan': {
        'id': 'plan-1',
        'type': 'send_reply',
        'risk': 'high',
        'confidence': 'high',
        'requires_approval': true,
        'recipients': ['ada@example.com'],
        'draft': 'Ada, got this.',
        'provider_ops': [
          {
            'provider': 'mail',
            'op': 'send_reply',
            'payload': {
              'thread_id': 't1',
              'calendar_payload': {
                'summary': 'Planning',
                'start_unix': 1745571600,
                'end_unix': 1745575200,
              },
            },
          }
        ],
        'citations': ['m1'],
        'reasoning_summary': 'Close contact with an open ask.',
        'undo_plan': {
          'available': false,
          'description': 'Replies cannot be silently undone.',
        },
        'feedback_state': 'unreviewed',
      },
    });

    expect(action.actionPlan, isNotNull);
    expect(action.actionPlan!.type, 'send_reply');
    expect(action.actionPlan!.risk, 'high');
    expect(action.actionPlan!.requiresApproval, isTrue);
    expect(action.actionPlan!.providerOps.single.payload['thread_id'], 't1');
    expect(
      action.actionPlan!.providerOps.single.payload['calendar_payload'],
      isA<Map<String, dynamic>>(),
    );
    expect(action.actionPlan!.citations, ['m1']);
  });
}
