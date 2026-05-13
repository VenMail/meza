import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/mail/mail_store.dart';
import 'package:mezaam/mail/mail_understanding.dart';

void main() {
  test('does not invent asks or commitments from neutral mail', () {
    final insights = inferMailInsights([
      _message(
        id: 'm1',
        subject: 'Weekly update',
        preview: 'Sharing the latest notes from the team sync.',
      ),
    ]);

    expect(insights, isEmpty);
  });

  test('does not turn another person saying "I will" into a user promise', () {
    final insights = inferMailInsights([
      _message(
        id: 'm1',
        subject: 'Launch checklist',
        preview: 'I will send the checklist by Friday.',
        isOutbound: false,
      ),
    ]);

    expect(
      insights.where((i) => i.kind == MailInsightKind.promise),
      isEmpty,
    );
    expect(
      insights.where((i) => i.kind == MailInsightKind.deadline),
      isNotEmpty,
    );
  });

  test('every extracted action signal carries a source citation', () {
    final insights = inferMailInsights([
      _message(
        id: 'm1',
        subject: 'Contract decision',
        preview: 'Can you approve the contract today? We decided to proceed.',
        unread: true,
      ),
      _message(
        id: 'm2',
        subject: 'Re: Contract decision',
        preview: 'I will review and send edits by EOD.',
        isOutbound: true,
      ),
    ]);

    expect(insights, isNotEmpty);
    for (final insight in insights) {
      expect(insight.citation, contains('Contract decision'));
      expect(insight.why, isNotEmpty);
      expect(insight.confidence, inInclusiveRange(0.0, 1.0));
    }
  });
}

MessageEnvelope _message({
  required String id,
  required String subject,
  required String preview,
  bool unread = false,
  bool isOutbound = false,
}) {
  return MessageEnvelope(
    id: id,
    accountId: 'a1',
    threadId: 't-$id',
    messageUid: 'uid-$id',
    subject: subject,
    bodyPreview: preview,
    fromAddress: isOutbound ? 'me@example.com' : 'sam@example.com',
    fromDomain: 'example.com',
    isOutbound: isOutbound,
    unread: unread,
    hasAttachments: false,
    sentAtMs: 1000,
    serverSeq: 1,
  );
}
