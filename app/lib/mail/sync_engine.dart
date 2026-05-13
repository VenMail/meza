// Delta-sync engine for the offline mail store.
//
// Two directions, both driven off [MailStore]:
//
//   1. **Pull**: fetch `/v1/mail/delta?account_id=X&since=<server_seq>`
//      and upsert every envelope + attachment meta in a single
//      transaction, then advance the cursor. If the gateway is down
//      we bump `failure_streak` and return silently — the UI never
//      blocks on this.
//
//   2. **Push**: drain `outbound_queue` oldest-first, calling
//      `/v1/mail/apply` for each op with the stored idempotency key.
//      A 2xx deletes the row; a 4xx non-retryable also deletes (with
//      the last_error logged elsewhere); a 5xx or network error just
//      bumps the attempt counter so we back off on the next pass.
//
// The engine is deliberately dumb about *when* to run — a host (app
// lifecycle observer, connectivity listener, timer, or user-pull refresh)
// drives [sync]. This keeps the class easy to unit-test by injecting a
// fake [MailApi].

import 'dart:async';
import 'dart:convert';

import '../contacts/contact_sync_service.dart';
import 'mail_store.dart';

/// HTTP surface the sync engine depends on. Implemented in
/// `app/lib/api/` against the gateway; swap for a fake in tests.
abstract class MailApi {
  /// Fetch envelopes with `server_seq > since`, up to `limit`.
  Future<DeltaBatch> fetchDelta({
    required String accountId,
    required int since,
    int limit = 200,
  });

  /// Apply a single outbound op; returns [ApplyResult.success] on 2xx,
  /// [ApplyResult.permanentFailure] on 4xx (don't retry), or
  /// [ApplyResult.transientFailure] on 5xx / network errors (retry later).
  Future<ApplyResult> applyOutbound({
    required String accountId,
    required String op,
    required String payloadJson,
    required String idempotencyKey,
  });
}

class DeltaBatch {
  final List<MessageEnvelope> envelopes;
  final List<AttachmentMeta> attachments;

  /// Highest server_seq observed in this batch. Callers advance the
  /// cursor to this value after a successful transaction.
  final int highWatermark;

  const DeltaBatch({
    required this.envelopes,
    required this.attachments,
    required this.highWatermark,
  });

  bool get isEmpty => envelopes.isEmpty && attachments.isEmpty;
}

enum ApplyResult { success, permanentFailure, transientFailure }

class SyncReport {
  final int pulledEnvelopes;
  final int pushedOps;
  final int transientFailures;
  final int permanentFailures;
  final String? lastError;

  const SyncReport({
    this.pulledEnvelopes = 0,
    this.pushedOps = 0,
    this.transientFailures = 0,
    this.permanentFailures = 0,
    this.lastError,
  });
}

class SyncEngine {
  SyncEngine(
    this._store,
    this._api, {
    ContactSyncService? contactSync,
  }) : _contactSync = contactSync;

  final MailStore _store;
  final MailApi _api;
  final ContactSyncService? _contactSync;

  /// Run one full sync cycle for [accountId]: pull first so local reads
  /// reflect the freshest state, then push any queued writes. Returns a
  /// [SyncReport] for telemetry / UI status bars.
  Future<SyncReport> sync(String accountId) async {
    final pull = await _pull(accountId);
    final push = await _pushPending();
    if (pull.transientFailures == 0 && push.transientFailures == 0) {
      await _store.markAccountSynced(
        accountId: accountId,
        nowMs: DateTime.now().millisecondsSinceEpoch,
      );
    }
    return SyncReport(
      pulledEnvelopes: pull.pulledEnvelopes,
      pushedOps: push.pushedOps,
      transientFailures: pull.transientFailures + push.transientFailures,
      permanentFailures: push.permanentFailures,
      lastError: push.lastError ?? pull.lastError,
    );
  }

  Future<SyncReport> _pull(String accountId) async {
    final since = await _store.lastServerSeq(accountId);
    final DeltaBatch batch;
    try {
      batch = await _api.fetchDelta(accountId: accountId, since: since);
    } catch (e) {
      await _store.bumpSyncFailure(accountId);
      return SyncReport(transientFailures: 1, lastError: '$e');
    }

    if (batch.isEmpty) {
      return const SyncReport();
    }

    // Resolve sender emails to person IDs if contact sync available
    final resolvedEnvelopes = await _resolveSenders(batch.envelopes);

    // Atomic transaction: messages + attachments + cursor update
    // Either all land or none do — prevents inconsistent state on crash
    await _store.applySyncBatch(
      accountId: accountId,
      messages: resolvedEnvelopes,
      attachments: batch.attachments,
      newServerSeq: batch.highWatermark,
      nowMs: DateTime.now().millisecondsSinceEpoch,
    );
    return SyncReport(pulledEnvelopes: resolvedEnvelopes.length);
  }

  Future<SyncReport> _pushPending() async {
    final pending = await _store.pendingOutbound();
    if (pending.isEmpty) return const SyncReport();

    var pushed = 0;
    var transient = 0;
    var permanent = 0;
    String? lastError;

    for (final op in pending) {
      final ApplyResult result;
      try {
        result = await _api.applyOutbound(
          accountId: op.accountId,
          op: op.op,
          payloadJson: op.payloadJson,
          idempotencyKey: op.idempotencyKey,
        );
      } catch (e) {
        transient++;
        lastError = '$e';
        await _store.markOutboundFailure(id: op.id, error: '$e');
        continue;
      }

      switch (result) {
        case ApplyResult.success:
          await _store.markOutboundSuccess(op.id);
          pushed++;
        case ApplyResult.permanentFailure:
          await _store.markOutboundPermanentFailure(
            id: op.id,
            error: 'provider rejected ${op.op}',
            failedAtMs: DateTime.now().millisecondsSinceEpoch,
          );
          permanent++;
          lastError = 'permanent failure for op ${op.op}';
        case ApplyResult.transientFailure:
          await _store.markOutboundFailure(
            id: op.id,
            error: 'transient: retry later',
          );
          transient++;
      }
    }

    return SyncReport(
      pushedOps: pushed,
      transientFailures: transient,
      permanentFailures: permanent,
      lastError: lastError,
    );
  }

  /// Resolve sender emails to person IDs and display names.
  /// Enriches envelopes with person_id and resolved_display_name.
  Future<List<MessageEnvelope>> _resolveSenders(
    List<MessageEnvelope> envelopes,
  ) async {
    if (_contactSync == null) return envelopes;

    final resolved = <MessageEnvelope>[];
    for (final envelope in envelopes) {
      // Skip outbound messages
      if (envelope.isOutbound) {
        resolved.add(envelope);
        continue;
      }

      // Look up person by sender email
      final personId = await _contactSync.resolveEmail(envelope.fromAddress);
      if (personId != null) {
        // Get display name (alias > contact name > email header)
        final displayName = await _contactSync.getDisplayName(
          personId,
          fallback: envelope.fromDisplay,
        );
        resolved.add(envelope.copyWith(
          personId: personId,
          resolvedDisplayName: displayName,
        ));
      } else {
        resolved.add(envelope);
      }
    }
    return resolved;
  }
}

/// Convenience payload helpers so call-sites don't reinvent JSON.
class OutboundPayloads {
  static String markRead({required String messageId, required bool read}) =>
      jsonEncode({'message_id': messageId, 'read': read});

  static String archive(String threadId) => jsonEncode({'thread_id': threadId});

  static String sendDraft({
    required String to,
    required String subject,
    required String body,
    List<String> attachmentIds = const [],
  }) =>
      jsonEncode({
        'to': to,
        'subject': subject,
        'body': body,
        'attachment_ids': attachmentIds,
      });
}
