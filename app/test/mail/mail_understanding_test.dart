import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/mail/mail_store.dart';
import 'package:mezaam/mail/mail_understanding.dart';

void main() {
  test('infers cited commitment and decision signals from cached mail', () {
    final messages = [
      _message(
        id: 'm1',
        subject: 'Launch approval',
        preview:
            'Can you please review the launch plan by tomorrow? We need your approval.',
        unread: true,
        sentAtMs: 3000,
      ),
      _message(
        id: 'm2',
        subject: 'Re: Launch approval',
        preview: 'I will send the final checklist by EOD.',
        isOutbound: true,
        sentAtMs: 2000,
      ),
      _message(
        id: 'm3',
        subject: 'Decision',
        preview: 'We decided to proceed with the contract.',
        sentAtMs: 1000,
      ),
    ];

    final insights = inferMailInsights(messages);

    expect(insights.map((i) => i.kind), contains(MailInsightKind.ask));
    expect(insights.map((i) => i.kind), contains(MailInsightKind.deadline));
    expect(insights.map((i) => i.kind), contains(MailInsightKind.promise));
    expect(insights.map((i) => i.kind), contains(MailInsightKind.decision));
    expect(
      insights.firstWhere((i) => i.kind == MailInsightKind.deadline).citation,
      contains('Launch approval'),
    );
  });

  test('builds relationship tone and risk guidance without durable claims', () {
    final messages = [
      _message(
        id: 'm1',
        subject: 'Blocked on deploy',
        preview: 'Quick update: we are blocked and need your thoughts ASAP.',
        unread: true,
        sentAtMs: 3000,
      ),
      _message(
        id: 'm2',
        subject: 'Thanks',
        preview: 'Thanks, appreciate the fast review.',
        sentAtMs: 2000,
      ),
    ];

    final understanding = inferRelationshipUnderstanding(messages);

    expect(understanding.openAsks, isNotEmpty);
    expect(understanding.friction, isNotEmpty);
    expect(understanding.toneGuidance, contains('answer'));
    expect(understanding.toneBasis, contains('Citations:'));
    expect(understanding.toneConfidence, inInclusiveRange(0.35, 0.78));
  });

  test('ignores automated security notices as action or relationship work', () {
    final insights = inferMailInsights([
      _message(
        id: 'm1',
        subject: 'New login to X from ChromeDesktop on Windows',
        preview:
            'If this was you, you can ignore this message. If this was not you, please reset your password today.',
        fromAddress: 'security@x.com',
        unread: true,
        sentAtMs: 4000,
      ),
    ]);

    expect(insights, isEmpty);
  });
}

MessageEnvelope _message({
  required String id,
  required String subject,
  required String preview,
  bool unread = false,
  bool isOutbound = false,
  String? fromAddress,
  int sentAtMs = 0,
}) {
  return MessageEnvelope(
    id: id,
    accountId: 'a1',
    threadId: 't-$id',
    messageUid: 'uid-$id',
    subject: subject,
    bodyPreview: preview,
    fromAddress:
        fromAddress ?? (isOutbound ? 'me@example.com' : 'ada@example.com'),
    fromDomain: (fromAddress ?? 'example.com').split('@').last,
    isOutbound: isOutbound,
    unread: unread,
    hasAttachments: false,
    sentAtMs: sentAtMs,
    serverSeq: sentAtMs,
  );
}
