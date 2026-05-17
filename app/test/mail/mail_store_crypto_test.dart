import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/mail/mail_store.dart';
import 'package:path/path.dart' as p;
import 'package:sqflite_common_ffi/sqflite_ffi.dart';

void main() {
  test('multi-word encrypted search tolerates one missing project term',
      () async {
    final dir = await Directory.systemTemp.createTemp('mezaam-search-test-');
    final store = await MailStore.open(overridePath: dir.path);
    addTearDown(() async {
      await store.close();
      await dir.delete(recursive: true);
    });

    await store.upsertAccount(MailAccount(
      id: 'account-1',
      email: 'user@example.com',
      label: 'Gmail',
      provider: 'gmail',
    ));
    await store.upsertMessage(MessageEnvelope(
      id: 'm1',
      accountId: 'account-1',
      threadId: 't1',
      messageUid: 'gmail-m1',
      subject: 'Cloudspace Reality Inc proposal',
      bodyPreview: 'Statement of work attached.',
      fromAddress: 'ada@example.com',
      fromDomain: 'example.com',
      isOutbound: false,
      unread: true,
      hasAttachments: false,
      sentAtMs: 2000,
      serverSeq: 1,
    ));
    await store.upsertMessage(MessageEnvelope(
      id: 'm2',
      accountId: 'account-1',
      threadId: 't2',
      messageUid: 'gmail-m2',
      subject: 'Cloudspace login alert',
      bodyPreview: 'A device signed in.',
      fromAddress: 'alerts@example.com',
      fromDomain: 'example.com',
      isOutbound: false,
      unread: true,
      hasAttachments: false,
      sentAtMs: 1000,
      serverSeq: 2,
    ));

    final results = await store.search('Cement Cloudspace Reality Inc');
    expect(results.map((m) => m.id), ['m1']);
  });

  test('mail cache encrypts raw rows while preserving reads and search',
      () async {
    final dir = await Directory.systemTemp.createTemp('mezaam-crypto-test-');
    final dbPath = p.join(dir.path, 'mail.db');
    final store = await MailStore.open(overridePath: dir.path);
    addTearDown(() async {
      await dir.delete(recursive: true);
    });

    await store.upsertAccount(MailAccount(
      id: 'account-1',
      email: 'user@example.com',
      label: 'Gmail',
      provider: 'gmail',
    ));
    await store.upsertMessage(MessageEnvelope(
      id: 'm1',
      accountId: 'account-1',
      threadId: 't1',
      messageUid: 'gmail-m1',
      subject: 'Roadmap',
      bodyPreview: 'Can you review?',
      fromAddress: 'ada@example.com',
      fromDomain: 'example.com',
      isOutbound: false,
      unread: true,
      hasAttachments: false,
      sentAtMs: 1000,
      serverSeq: 1,
    ));
    await store.upsertAttachmentMeta(AttachmentMeta(
      id: 'a1',
      messageId: 'm1',
      filename: 'roadmap.pdf',
      contentType: 'application/pdf',
      sizeBytes: 1234,
      sha256: 'abc',
    ));
    final task = await store.createMailTask(
      messageId: 'm1',
      taskType: 'follow_up',
      title: '',
      note: 'Ask about the Q2 date.',
      dueAtMs: 86400000,
      nowMs: 2000,
    );
    final fact = await store.saveRelationshipFactForEmail(
      email: 'ada@example.com',
      label: 'preference',
      value: 'Prefers concise project updates.',
      source: 'user correction',
      sourceMessageId: 'm1',
      sourceThreadId: 't1',
      nowMs: 3000,
    );

    expect((await store.findById('m1'))!.fromAddress, 'ada@example.com');
    expect((await store.search('Roadmap')).single.id, 'm1');
    expect((await store.search('ada')).single.id, 'm1');
    expect((await store.searchFiltered('', onlyUnread: true)).single.id, 'm1');
    expect((await store.messagesForAddress('ada@example.com')).single.id, 'm1');
    expect(
      (await store.relationshipFactsForEmail('ada@example.com')).single.value,
      fact.value,
    );
    expect(task!.title, 'Follow up with ada@example.com');
    final queued = await store.pendingOutbound();
    expect(jsonDecode(queued.single.payloadJson),
        containsPair('task_type', 'follow_up'));

    await store.close();

    sqfliteFfiInit();
    final raw = await databaseFactoryFfi.openDatabase(dbPath);
    addTearDown(raw.close);
    final message = (await raw.query('messages')).single;
    final account = (await raw.query('accounts')).single;
    final taskRow = (await raw.query('mail_tasks')).single;
    final outbound = (await raw.query('outbound_queue')).single;
    final attachment = (await raw.query('attachments')).single;
    final factRow = (await raw.query('relationship_facts')).single;
    final classification = (await raw.query('mail_classifications')).single;
    final senderIdentity = (await raw.query('sender_identities')).single;
    final threadState = (await raw.query('thread_states')).single;

    expect(message['subject'], isNot('Roadmap'));
    expect(message['body_preview'], isNot('Can you review?'));
    expect(message['from_address'], isNot('ada@example.com'));
    expect(account['email'], isNot('user@example.com'));
    expect(taskRow['title'], isNot('Follow up with ada@example.com'));
    expect(outbound['payload'], isNot(contains('Q2 date')));
    expect(attachment['filename'], isNot('roadmap.pdf'));
    expect(factRow['value'], isNot('Prefers concise project updates.'));
    expect(classification['evidence_json'], isNot(contains('review')));
    expect(senderIdentity['email'], isNot('ada@example.com'));
    expect(threadState['evidence_json'], isNot(contains('review')));
    for (final value in [
      message['subject'],
      message['body_preview'],
      message['from_address'],
      account['email'],
      taskRow['title'],
      outbound['payload'],
      attachment['filename'],
      factRow['label'],
      factRow['value'],
      factRow['source'],
      classification['reason_codes_json'],
      classification['evidence_json'],
      classification['citations_json'],
      senderIdentity['email'],
      senderIdentity['display_name'],
      senderIdentity['reason_codes_json'],
      threadState['evidence_json'],
    ]) {
      expect(value, isA<String>());
      expect(value as String, startsWith('enc:v1:'));
    }
  });
}
