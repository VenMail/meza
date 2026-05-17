import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/mail/mail_store.dart';

void main() {
  test('needs-user snapshot is one latest cited message per thread', () async {
    final dir = await Directory.systemTemp.createTemp('mezaam-intel-thread-');
    final store = await MailStore.open(overridePath: dir.path);
    addTearDown(() async {
      await store.close();
      await dir.delete(recursive: true);
    });

    await _account(store);
    await store.upsertMessages([
      _message(
        id: 'm-new',
        threadId: 't1',
        subject: 'AfriDiva proposal',
        preview: 'Can you review the proposal by Friday?',
        sentAtMs: 2000,
        fromDisplay: 'Ada Okafor',
      ),
      _message(
        id: 'm-old',
        threadId: 't1',
        subject: 'AfriDiva proposal',
        preview: 'Sharing this for context.',
        sentAtMs: 1000,
        fromDisplay: 'Ada Okafor',
      ),
    ]);

    final needs = await store.classifiedMessages(needsUserOnly: true);
    expect(needs, hasLength(1));
    expect(needs.single.envelope.id, 'm-new');
    expect(await store.countClassifiedMessages(needsUserOnly: true), 1);

    await store.markRead(messageId: 'm-new', read: true, nowMs: 3000);
    expect(await store.countClassifiedMessages(needsUserOnly: true), 0);
  });

  test('archiving clearable mail immediately removes it from canonical stats',
      () async {
    final dir = await Directory.systemTemp.createTemp('mezaam-intel-clear-');
    final store = await MailStore.open(overridePath: dir.path);
    addTearDown(() async {
      await store.close();
      await dir.delete(recursive: true);
    });

    await _account(store);
    await store.upsertMessage(_message(
      id: 'alert',
      threadId: 'alert-thread',
      from: 'googlealerts-noreply@google.com',
      subject: 'Google Alert - coin',
      preview: 'coin and finance alerts',
      isBulk: true,
      listId: 'google-alerts.google.com',
    ));

    expect(await store.countClassifiedMessages(actionState: 'can_clear'), 1);
    await store.archive(messageId: 'alert', nowMs: 3000);
    expect(await store.countClassifiedMessages(actionState: 'can_clear'), 0);
    expect(await store.undoArchive(messageId: 'alert'), isTrue);
    expect(await store.countClassifiedMessages(actionState: 'can_clear'), 1);
  });

  test('relationship profile updates are idempotent across reclassification',
      () async {
    final dir = await Directory.systemTemp.createTemp('mezaam-intel-person-');
    final store = await MailStore.open(overridePath: dir.path);
    addTearDown(() async {
      await store.close();
      await dir.delete(recursive: true);
    });

    await _account(store);
    await store.upsertMessage(_message(
      id: 'human',
      threadId: 'human-thread',
      subject: 'Partnership proposal',
      preview: 'Can you review this partnership proposal?',
      fromDisplay: 'Ada Okafor',
    ));

    var profiles = await store.listRelationshipProfiles();
    expect(profiles, hasLength(1));
    expect(profiles.single.messageCount, 1);
    expect(profiles.single.openCount, 1);

    await store.markRead(messageId: 'human', read: true, nowMs: 3000);
    profiles = await store.listRelationshipProfiles();
    expect(profiles.single.messageCount, 1);
    expect(profiles.single.openCount, 0);
  });
}

Future<void> _account(MailStore store) {
  return store.upsertAccount(MailAccount(
    id: 'account-1',
    email: 'user@example.com',
    label: 'Gmail',
    provider: 'gmail',
  ));
}

MessageEnvelope _message({
  required String id,
  required String threadId,
  String from = 'ada@clientco.com',
  String? fromDisplay,
  required String subject,
  required String preview,
  int sentAtMs = 1000,
  bool isBulk = false,
  String? listId,
}) {
  return MessageEnvelope(
    id: id,
    accountId: 'account-1',
    threadId: threadId,
    messageUid: 'uid-$id',
    subject: subject,
    bodyPreview: preview,
    fromAddress: from,
    fromDomain: from.contains('@') ? from.split('@').last : '',
    fromDisplay: fromDisplay,
    isOutbound: false,
    unread: true,
    hasAttachments: false,
    sentAtMs: sentAtMs,
    serverSeq: sentAtMs,
    isBulk: isBulk,
    listId: listId,
  );
}
