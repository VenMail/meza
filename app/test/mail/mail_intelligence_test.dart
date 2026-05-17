import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/mail/mail_intelligence.dart';

void main() {
  test('deterministic classifier blocks list and role-account false positives',
      () {
    final cases = [
      _case(
        id: 'google-alert',
        from: 'googlealerts-noreply@google.com',
        subject: 'Google Alert - coin',
        preview: 'coin alerts and news',
        isBulk: true,
        listId: 'google-alerts.google.com',
      ),
      _case(
        id: 'cloudflare-marketing',
        from: 'cfmarketing@cloudflare.com',
        subject: '[Article] Modernize apps faster',
        preview: 'unsubscribe from Cloudflare marketing',
        unsubscribeUrl: 'https://cloudflare.com/unsubscribe',
      ),
      _case(
        id: 'support-receipt',
        from: 'support@example.com',
        subject: 'Withdrawal Successful',
        preview: 'Your transaction receipt is attached.',
      ),
      _case(
        id: 'venmail-monitor',
        from: 'hello@venmail.io',
        subject: '[ALERT] Monitor issue',
        preview: 'https://m.venmail.io HEAD request failed',
      ),
    ];

    for (final input in cases) {
      final result = classifyMailIntelligence(
        input,
        senderKey: 'sender-${input.id}',
        nowMs: 1000,
      );
      expect(result.classification.category, isNot('personal'),
          reason: input.id);
      expect(result.threadState.openLoopOwner, isNot('user'), reason: input.id);
      expect(result.relationshipProfile, isNull, reason: input.id);
      expect(result.projectCluster, isNull, reason: input.id);
    }
  });

  test('named human request becomes needs_user with cited evidence', () {
    final result = classifyMailIntelligence(
      _case(
        id: 'human-request',
        from: 'ada@clientco.com',
        fromDisplay: 'Ada Okafor',
        subject: 'AfriDiva partnership proposal',
        preview: 'Can you review the proposal by Friday and share thoughts?',
      ),
      senderKey: 'ada',
      nowMs: 1000,
    );

    expect(result.senderIdentity.identityKind, 'person');
    expect(result.classification.actionState, 'needs_user');
    expect(result.threadState.openLoopOwner, 'user');
    expect(result.threadState.requestType, 'review');
    expect(result.relationshipProfile, isNotNull);
    expect(result.projectCluster, isNotNull);
    expect(
        result.classification.citations.single['message_id'], 'human-request');
  });

  test('generic newsletter words cannot create projects', () {
    final result = classifyMailIntelligence(
      _case(
        id: 'newsletter-launch-payment',
        from: 'newsletter@startupdigest.com',
        subject: 'Launch payment trends',
        preview: 'This week in funding, launch and payments. Unsubscribe',
        isBulk: true,
        unsubscribeUrl: 'https://startupdigest.com/unsubscribe',
      ),
      senderKey: 'digest',
      nowMs: 1000,
    );

    expect(result.classification.category, 'news_interests');
    expect(result.projectCluster, isNull);
  });

  test('human-looking promotional sender does not become a relationship', () {
    final result = classifyMailIntelligence(
      _case(
        id: 'display-name-promo',
        from: 'jane@events.example',
        fromDisplay: 'Jane',
        subject: 'Limited time founder webinar',
        preview: 'Claim your discount and reserve your seat. Learn more.',
      ),
      senderKey: 'jane-events',
      nowMs: 1000,
    );

    expect(result.senderIdentity.identityKind, 'role_account');
    expect(result.senderIdentity.roleType, 'marketing');
    expect(result.classification.category, 'news_interests');
    expect(result.threadState.openLoopOwner, isNot('user'));
    expect(result.relationshipProfile, isNull);
  });
}

MailIntelligenceInput _case({
  required String id,
  required String from,
  String fromDisplay = '',
  required String subject,
  required String preview,
  bool isBulk = false,
  String? listId,
  String? unsubscribeUrl,
}) {
  final domain = from.contains('@') ? from.split('@').last : '';
  return MailIntelligenceInput(
    id: id,
    accountId: 'account-1',
    threadId: 'thread-$id',
    subject: subject,
    bodyPreview: preview,
    fromAddress: from,
    fromDomain: domain,
    fromDisplay: fromDisplay.isEmpty ? null : fromDisplay,
    isOutbound: false,
    unread: true,
    folder: 'inbox',
    sentAtMs: 100,
    serverSeq: 1,
    personId: null,
    resolvedDisplayName: null,
    authDkim: 1,
    authSpf: 1,
    authDmarc: 1,
    isBulk: isBulk,
    listId: listId,
    unsubscribeUrl: unsubscribeUrl,
  );
}
