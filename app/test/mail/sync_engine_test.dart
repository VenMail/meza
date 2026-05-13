import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:mezaam/mail/mail_store.dart';
import 'package:mezaam/mail/sync_engine.dart';

class _FakeMailApi implements MailApi {
  _FakeMailApi(this.result);

  final ApplyResult result;

  @override
  Future<ApplyResult> applyOutbound({
    required String accountId,
    required String op,
    required String payloadJson,
    required String idempotencyKey,
  }) async {
    return result;
  }

  @override
  Future<DeltaBatch> fetchDelta({
    required String accountId,
    required int since,
    int limit = 200,
  }) async {
    return const DeltaBatch(
      envelopes: [],
      attachments: [],
      highWatermark: 0,
    );
  }
}

void main() {
  test('permanent outbound failure is kept in failed action history', () async {
    final dir = await Directory.systemTemp.createTemp('mezaam-sync-test-');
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
    await store.enqueueOutbound(
      accountId: 'account-1',
      op: 'unsubscribe',
      payloadJson: '{"message_id":"m1"}',
      idempotencyKey: 'unsubscribe-m1',
      nowMs: 1000,
    );

    final report =
        await SyncEngine(store, _FakeMailApi(ApplyResult.permanentFailure))
            .sync('account-1');

    expect(report.permanentFailures, 1);
    expect(await store.pendingOutbound(), isEmpty);
    final failed = await store.failedOutbound();
    expect(failed, hasLength(1));
    expect(failed.single.op, 'unsubscribe');
    expect(failed.single.error, contains('provider rejected'));
  });

  test('mail task creation is constrained and queued for backend sync',
      () async {
    final dir = await Directory.systemTemp.createTemp('mezaam-task-test-');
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

    final task = await store.createMailTask(
      messageId: 'm1',
      taskType: 'follow_up',
      title: '',
      note: 'Ask about the Q2 date.',
      dueAtMs: 86400000,
      nowMs: 2000,
    );

    expect(task, isNotNull);
    expect(task!.taskType, 'follow_up');
    expect(task.title, 'Follow up with ada@example.com');
    final queued = await store.pendingOutbound();
    expect(queued.single.op, 'convert_to_task');
    final payload =
        jsonDecode(queued.single.payloadJson) as Map<String, dynamic>;
    expect(payload['task_type'], 'follow_up');
    expect(payload['due_at_unix'], 86400);
  });

  test('snooze archives locally and creates a reminder op', () async {
    final dir = await Directory.systemTemp.createTemp('mezaam-snooze-test-');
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

    final task = await store.snoozeMessage(
      messageId: 'm1',
      dueAtMs: 86400000,
      note: 'Bring this back.',
      nowMs: 2000,
    );

    expect(task, isNotNull);
    expect(task!.taskType, 'reminder');
    expect((await store.findById('m1'))!.folder, 'archive');
    final queued = await store.pendingOutbound();
    expect(queued.single.op, 'snooze');
    final payload =
        jsonDecode(queued.single.payloadJson) as Map<String, dynamic>;
    expect(payload['title'], 'Snoozed: Roadmap');
    expect(payload['due_at_unix'], 86400);
  });
}
