import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/briefings/briefing_model.dart';

void main() {
  test('BriefingCard evidence ids include bucket and action citations', () {
    final card = BriefingCard.fromJson(const {
      'id': 'briefing-career',
      'category': 'career',
      'headline': 'Project replies waiting',
      'spoken_line': 'Project replies waiting.',
      'body': 'Ada and Ben need follow-up.',
      'cited_email_ids': ['top-1', 'shared'],
      'day_buckets': [
        {
          'day_label': 'Today',
          'day_start_unix': 1,
          'day_end_unix': 2,
          'mail_count_total': 3,
          'mail_count_shown': 3,
          'summary_150': 'Ada and Ben need follow-up.',
          'named_atoms': [
            {
              'contact': 'Ada',
              'atom': 'asked for review',
              'mail_id': 'atom-1',
            }
          ],
          'grouped_atoms': [
            {
              'label': 'checking in',
              'count': 2,
              'mail_ids': ['group-1', 'shared'],
            }
          ],
          'source_mail_ids': ['source-1'],
        }
      ],
      'recommended_action': {
        'kind': 'reply',
        'verb_label': 'Reply to Ada',
        'rationale': 'Ada asked for review.',
        'confidence': 'high',
        'action_plan': {
          'id': 'plan-1',
          'type': 'send_reply',
          'risk': 'high',
          'confidence': 'high',
          'requires_approval': true,
          'citations': ['plan-1', 'atom-1'],
          'reasoning_summary': 'Ada asked for review.',
          'feedback_state': 'unreviewed',
        },
      },
    });

    expect(
      card.evidenceEmailIds,
      ['top-1', 'shared', 'plan-1', 'atom-1', 'group-1', 'source-1'],
    );
  });

  test('BriefingSet parsing tolerates thin or partially malformed payloads',
      () {
    final set = BriefingSet.fromJson(const {
      'generated_at_unix': '1778880000',
      'previous_briefing_unix': 1778870000.0,
      'spoken_intro': null,
      'cards': [
        {
          'category': 'news',
          'headline': null,
          'mood': '4',
          'day_buckets': [
            {
              'mail_count_total': 2.0,
              'mail_count_shown': '1',
              'named_atoms': [
                {'contact': 'Nora', 'atom': 'sent a note', 'mail_id': 'm1'},
                'bad atom',
              ],
              'grouped_atoms': [
                {
                  'label': 'updates',
                  'count': 2.0,
                  'mail_ids': ['m2']
                },
              ],
            }
          ],
        },
        'bad card',
      ],
    });

    expect(set.generatedAtUnix, 1778880000);
    expect(set.previousBriefingUnix, 1778870000);
    expect(set.spokenIntro, isEmpty);
    expect(set.cards, hasLength(1));
    expect(set.cards.single.id, 'briefing-news_interests');
    expect(set.cards.single.category, BriefingCategory.newsInterests);
    expect(set.cards.single.dayBuckets.single.mailCountShown, 1);
    expect(set.cards.single.evidenceEmailIds, ['m1', 'm2']);
  });

  test('BriefingCard primarySummary prefers the spoken TTS line', () {
    final spoken = BriefingCard.fromJson(const {
      'id': 'briefing-personal',
      'category': 'personal',
      'headline': 'Mom and Ben',
      'spoken_line': 'Mom wrote from the garden. Ben still needs a reply.',
      'body': 'Mom wrote. Ben needs a reply.',
      'mood': 1,
    });
    final silent = BriefingCard.fromJson(const {
      'id': 'briefing-career',
      'category': 'career',
      'headline': 'Work',
      'spoken_line': '',
      'body': 'Mara needs pricing.',
      'mood': 3,
    });

    expect(
      spoken.primarySummary,
      'Mom wrote from the garden. Ben still needs a reply.',
    );
    expect(silent.primarySummary, 'Mara needs pricing.');
  });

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
