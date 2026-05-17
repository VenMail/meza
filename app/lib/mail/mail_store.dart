// Offline-first mail store backed by sqflite + FTS5.
//
// Design goals (the "WhatsApp for mail" UX):
//
//   * The UI reads only from this local database. It never blocks on the
//     network. If the gateway is offline, users can still browse, search
//     and read their cached mail.
//   * All writes go through `enqueueOutbound()` first so the mutation is
//     durable before the sync worker replays it upstream. This preserves
//     user intent across reboots and flight-mode transitions.
//   * Full-text search uses SQLite's FTS5 virtual table (Porter stemmer +
//     unicode61 tokenizer). Triggers keep the FTS index in lockstep with
//     the base `messages` table so search results never drift.
//
// Schema versioning lives in `_kSchemaVersion`. Bumps run the migration
// block in `_onUpgrade`; new installs use `_onCreate` straight to the
// latest version.

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart' show debugPrint, immutable, kIsWeb;
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';
import 'package:sqflite_common_ffi/sqflite_ffi.dart';
import 'package:sqflite_common_ffi_web/sqflite_ffi_web.dart';

import '../contacts/contact_profile.dart';
import 'mail_cache_crypto.dart';
import 'mail_intelligence.dart';

const int _kSchemaVersion = 8;
const String _kSqliteWasmVersion = '20260511';

/// One mail account cached locally (mirror of server-side imap_account /
/// email_account rows).
class MailAccount {
  final String id;
  final String email;
  final String label;
  final String provider; // 'venmail' | 'imap' | 'gmail'
  final int? lastSyncAtMs;

  MailAccount({
    required this.id,
    required this.email,
    required this.label,
    required this.provider,
    this.lastSyncAtMs,
  });

  Map<String, Object?> toRow() => {
        'id': id,
        'email': email,
        'label': label,
        'provider': provider,
        'last_sync_at': lastSyncAtMs,
      };

  static MailAccount fromRow(Map<String, Object?> r) => MailAccount(
        id: r['id']! as String,
        email: r['email']! as String,
        label: r['label']! as String,
        provider: r['provider']! as String,
        lastSyncAtMs: r['last_sync_at'] as int?,
      );
}

/// Compact message envelope — the shape the UI needs for list views and
/// offline search. Full body retrieval happens via a separate
/// `MessageBodyLoader` (not in this file) backed by the server when online
/// or the body cache on disk when offline.
class MessageEnvelope {
  final String id;
  final String accountId;
  final String threadId;
  final String messageUid;
  final String subject;
  final String bodyPreview;
  final String fromAddress;
  final String fromDomain;
  final String? fromDisplay; // Display name from email header
  final bool isOutbound;
  final bool unread;
  final bool hasAttachments;
  final String folder;
  final int sentAtMs;
  final int serverSeq;
  // Contact resolution fields (nullable until resolved)
  final String? personId;
  final String? resolvedDisplayName;
  // Sender geography from the Received-chain GeoIP decode.
  final String? originCountry;
  final String? originCity;
  // Authentication-Results parse: 1 = pass, -1 = fail, 0 = unknown.
  final int authDkim;
  final int authSpf;
  final int authDmarc;
  // Bulk classification + List-Unsubscribe.
  final bool isBulk;
  final String? listId;
  final String? unsubscribeUrl;
  // Threading hints for cross-provider conversation reconstruction.
  final String? inReplyTo;
  final String? referencesChain;

  MessageEnvelope({
    required this.id,
    required this.accountId,
    required this.threadId,
    required this.messageUid,
    required this.subject,
    required this.bodyPreview,
    required this.fromAddress,
    required this.fromDomain,
    this.fromDisplay,
    required this.isOutbound,
    required this.unread,
    required this.hasAttachments,
    this.folder = 'inbox',
    required this.sentAtMs,
    required this.serverSeq,
    this.originCountry,
    this.originCity,
    this.authDkim = 0,
    this.authSpf = 0,
    this.authDmarc = 0,
    this.isBulk = false,
    this.listId,
    this.unsubscribeUrl,
    this.inReplyTo,
    this.referencesChain,
    this.personId,
    this.resolvedDisplayName,
  });

  Map<String, Object?> toRow() => {
        'id': id,
        'account_id': accountId,
        'thread_id': threadId,
        'message_uid': messageUid,
        'subject': subject,
        'body_preview': bodyPreview,
        'from_address': fromAddress,
        'from_domain': fromDomain,
        'from_display': fromDisplay,
        'is_outbound': isOutbound ? 1 : 0,
        'unread': unread ? 1 : 0,
        'has_attachments': hasAttachments ? 1 : 0,
        'folder': folder,
        'sent_at': sentAtMs,
        'server_seq': serverSeq,
        'origin_country': originCountry,
        'origin_city': originCity,
        'auth_dkim': authDkim,
        'auth_spf': authSpf,
        'auth_dmarc': authDmarc,
        'is_bulk': isBulk ? 1 : 0,
        'list_id': listId,
        'unsubscribe_url': unsubscribeUrl,
        'in_reply_to': inReplyTo,
        'references_chain': referencesChain,
        'person_id': personId,
        'resolved_display_name': resolvedDisplayName,
      };

  static MessageEnvelope fromRow(Map<String, Object?> r) => MessageEnvelope(
        id: r['id']! as String,
        accountId: r['account_id']! as String,
        threadId: r['thread_id']! as String,
        messageUid: r['message_uid']! as String,
        subject: (r['subject'] as String?) ?? '',
        bodyPreview: (r['body_preview'] as String?) ?? '',
        fromAddress: (r['from_address'] as String?) ?? '',
        fromDomain: (r['from_domain'] as String?) ?? '',
        fromDisplay: r['from_display'] as String?,
        isOutbound: (r['is_outbound'] as int? ?? 0) == 1,
        unread: (r['unread'] as int? ?? 1) == 1,
        hasAttachments: (r['has_attachments'] as int? ?? 0) == 1,
        folder: (r['folder'] as String?) ?? 'inbox',
        sentAtMs: (r['sent_at'] as int?) ?? 0,
        serverSeq: (r['server_seq'] as int?) ?? 0,
        originCountry: r['origin_country'] as String?,
        originCity: r['origin_city'] as String?,
        authDkim: (r['auth_dkim'] as int?) ?? 0,
        authSpf: (r['auth_spf'] as int?) ?? 0,
        authDmarc: (r['auth_dmarc'] as int?) ?? 0,
        isBulk: ((r['is_bulk'] as int?) ?? 0) == 1,
        listId: r['list_id'] as String?,
        unsubscribeUrl: r['unsubscribe_url'] as String?,
        inReplyTo: r['in_reply_to'] as String?,
        referencesChain: r['references_chain'] as String?,
        personId: r['person_id'] as String?,
        resolvedDisplayName: r['resolved_display_name'] as String?,
      );

  /// Create a copy with updated fields.
  MessageEnvelope copyWith({
    String? personId,
    String? resolvedDisplayName,
  }) {
    return MessageEnvelope(
      id: id,
      accountId: accountId,
      threadId: threadId,
      messageUid: messageUid,
      subject: subject,
      bodyPreview: bodyPreview,
      fromAddress: fromAddress,
      fromDomain: fromDomain,
      fromDisplay: fromDisplay,
      isOutbound: isOutbound,
      unread: unread,
      hasAttachments: hasAttachments,
      folder: folder,
      sentAtMs: sentAtMs,
      serverSeq: serverSeq,
      originCountry: originCountry,
      originCity: originCity,
      authDkim: authDkim,
      authSpf: authSpf,
      authDmarc: authDmarc,
      isBulk: isBulk,
      listId: listId,
      unsubscribeUrl: unsubscribeUrl,
      inReplyTo: inReplyTo,
      referencesChain: referencesChain,
      personId: personId ?? this.personId,
      resolvedDisplayName: resolvedDisplayName ?? this.resolvedDisplayName,
    );
  }

  /// Best-confidence authentication state across DKIM / SPF / DMARC.
  /// Used by the trust-badge dot in EmailSummaryCard.
  ///   * `1`  = at least one mechanism passed and none failed
  ///   * `-1` = at least one mechanism failed
  ///   * `0`  = unknown
  int get authVerdict {
    if (authDkim < 0 || authSpf < 0 || authDmarc < 0) return -1;
    if (authDkim > 0 || authSpf > 0 || authDmarc > 0) return 1;
    return 0;
  }

  GeoTagLocal? get geo {
    if ((originCountry == null || originCountry!.isEmpty) &&
        (originCity == null || originCity!.isEmpty)) {
      return null;
    }
    return GeoTagLocal(country: originCountry, city: originCity);
  }

  /// Effective display name for UI.
  /// Priority: resolved name > from header > email address.
  String get effectiveDisplayName {
    return resolvedDisplayName ?? fromDisplay ?? fromAddress;
  }
}

/// Lightweight geo tag bound to a stored envelope row. Mirrors the
/// `GeoTag` carried in the briefing wire model so EmailSummaryCard can
/// accept either source.
@immutable
class GeoTagLocal {
  final String? country;
  final String? city;
  const GeoTagLocal({this.country, this.city});

  String get label {
    final c = city;
    final co = country;
    if (c != null && c.isNotEmpty && co != null && co.isNotEmpty) {
      return '$c · $co';
    }
    return c ?? co ?? '';
  }

  bool get isEmpty => (country?.isEmpty ?? true) && (city?.isEmpty ?? true);
}

/// One cached attachment's metadata. The bytes live in the
/// [AttachmentCache] (separate class; see `attachment_cache.dart`). This
/// row is the authoritative "is it downloaded?" pointer.
class AttachmentMeta {
  final String id;
  final String messageId;
  final String filename;
  final String contentType;
  final int sizeBytes;
  final String sha256;
  final String? cachedPath;
  final int lastAccessedMs;

  AttachmentMeta({
    required this.id,
    required this.messageId,
    required this.filename,
    required this.contentType,
    required this.sizeBytes,
    required this.sha256,
    this.cachedPath,
    this.lastAccessedMs = 0,
  });

  Map<String, Object?> toRow() => {
        'id': id,
        'message_id': messageId,
        'filename': filename,
        'content_type': contentType,
        'size_bytes': sizeBytes,
        'sha256': sha256,
        'cached_path': cachedPath,
        'last_accessed': lastAccessedMs,
      };

  static AttachmentMeta fromRow(Map<String, Object?> r) => AttachmentMeta(
        id: r['id']! as String,
        messageId: r['message_id']! as String,
        filename: (r['filename'] as String?) ?? 'attachment',
        contentType:
            (r['content_type'] as String?) ?? 'application/octet-stream',
        sizeBytes: (r['size_bytes'] as int?) ?? 0,
        sha256: (r['sha256'] as String?) ?? '',
        cachedPath: r['cached_path'] as String?,
        lastAccessedMs: (r['last_accessed'] as int?) ?? 0,
      );
}

/// A pending outbound operation (mark-read, archive, send-draft, ...).
/// Drained by the sync engine on reconnection.
class OutboundOp {
  final int id;
  final String accountId;
  final String op;
  final String payloadJson;
  final String idempotencyKey;
  final int attempts;
  final int createdAtMs;
  final String? lastError;

  OutboundOp({
    required this.id,
    required this.accountId,
    required this.op,
    required this.payloadJson,
    required this.idempotencyKey,
    required this.attempts,
    required this.createdAtMs,
    this.lastError,
  });

  static OutboundOp fromRow(Map<String, Object?> r) => OutboundOp(
        id: r['id']! as int,
        accountId: r['account_id']! as String,
        op: r['op']! as String,
        payloadJson: (r['payload'] as String?) ?? '{}',
        idempotencyKey: r['idempotency_key']! as String,
        attempts: (r['attempts'] as int?) ?? 0,
        createdAtMs: (r['created_at'] as int?) ?? 0,
        lastError: r['last_error'] as String?,
      );
}

/// A provider action that will not be retried automatically because the
/// gateway classified it as a permanent failure.
class FailedOutboundOp {
  final int id;
  final String accountId;
  final String op;
  final String payloadJson;
  final String idempotencyKey;
  final int attempts;
  final String error;
  final int createdAtMs;
  final int failedAtMs;

  FailedOutboundOp({
    required this.id,
    required this.accountId,
    required this.op,
    required this.payloadJson,
    required this.idempotencyKey,
    required this.attempts,
    required this.error,
    required this.createdAtMs,
    required this.failedAtMs,
  });

  static FailedOutboundOp fromRow(Map<String, Object?> r) => FailedOutboundOp(
        id: r['id']! as int,
        accountId: r['account_id']! as String,
        op: r['op']! as String,
        payloadJson: (r['payload'] as String?) ?? '{}',
        idempotencyKey: r['idempotency_key']! as String,
        attempts: (r['attempts'] as int?) ?? 0,
        error: (r['error'] as String?) ?? 'Provider rejected this action.',
        createdAtMs: (r['created_at'] as int?) ?? 0,
        failedAtMs: (r['failed_at'] as int?) ?? 0,
      );
}

@immutable
class MailTask {
  final String id;
  final String accountId;
  final String messageId;
  final String threadId;
  final String taskType; // reminder | follow_up
  final String title;
  final String note;
  final String sourceSubject;
  final String sourceFrom;
  final int dueAtMs;
  final String status;
  final int createdAtMs;
  final int updatedAtMs;

  const MailTask({
    required this.id,
    required this.accountId,
    required this.messageId,
    required this.threadId,
    required this.taskType,
    required this.title,
    required this.note,
    required this.sourceSubject,
    required this.sourceFrom,
    required this.dueAtMs,
    required this.status,
    required this.createdAtMs,
    required this.updatedAtMs,
  });

  static MailTask fromRow(Map<String, Object?> r) => MailTask(
        id: r['id']! as String,
        accountId: r['account_id']! as String,
        messageId: r['message_id']! as String,
        threadId: r['thread_id']! as String,
        taskType: (r['task_type'] as String?) ?? 'reminder',
        title: (r['title'] as String?) ?? '',
        note: (r['note'] as String?) ?? '',
        sourceSubject: (r['source_subject'] as String?) ?? '',
        sourceFrom: (r['source_from'] as String?) ?? '',
        dueAtMs: (r['due_at'] as int?) ?? 0,
        status: (r['status'] as String?) ?? 'open',
        createdAtMs: (r['created_at'] as int?) ?? 0,
        updatedAtMs: (r['updated_at'] as int?) ?? 0,
      );
}

/// User-editable relationship memory fact.
///
/// The lookup key is a normalized-email hash, so the local database can fetch
/// facts for a person without keeping a plaintext email index.
@immutable
class RelationshipFact {
  final String id;
  final String personKey;
  final String label;
  final String value;
  final String source;
  final String? sourceMessageId;
  final String? sourceThreadId;
  final double confidence;
  final int createdAtMs;
  final int updatedAtMs;
  final int? deletedAtMs;

  const RelationshipFact({
    required this.id,
    required this.personKey,
    required this.label,
    required this.value,
    required this.source,
    this.sourceMessageId,
    this.sourceThreadId,
    this.confidence = 1.0,
    required this.createdAtMs,
    required this.updatedAtMs,
    this.deletedAtMs,
  });

  Map<String, Object?> toRow() => {
        'id': id,
        'person_key': personKey,
        'label': label,
        'value': value,
        'source': source,
        'source_message_id': sourceMessageId,
        'source_thread_id': sourceThreadId,
        'confidence': confidence,
        'created_at': createdAtMs,
        'updated_at': updatedAtMs,
        'deleted_at': deletedAtMs,
      };

  static RelationshipFact fromRow(Map<String, Object?> r) => RelationshipFact(
        id: r['id']! as String,
        personKey: r['person_key']! as String,
        label: (r['label'] as String?) ?? '',
        value: (r['value'] as String?) ?? '',
        source: (r['source'] as String?) ?? 'user',
        sourceMessageId: r['source_message_id'] as String?,
        sourceThreadId: r['source_thread_id'] as String?,
        confidence: (r['confidence'] as num?)?.toDouble() ?? 1.0,
        createdAtMs: (r['created_at'] as int?) ?? 0,
        updatedAtMs: (r['updated_at'] as int?) ?? 0,
        deletedAtMs: r['deleted_at'] as int?,
      );
}

@immutable
class SyncCursorInfo {
  final String accountId;
  final int lastServerSeq;
  final int lastPulledAtMs;
  final int failureStreak;

  const SyncCursorInfo({
    required this.accountId,
    required this.lastServerSeq,
    required this.lastPulledAtMs,
    required this.failureStreak,
  });

  static SyncCursorInfo fromRow(Map<String, Object?> r) => SyncCursorInfo(
        accountId: r['account_id']! as String,
        lastServerSeq: (r['last_server_seq'] as int?) ?? 0,
        lastPulledAtMs: (r['last_pulled_at'] as int?) ?? 0,
        failureStreak: (r['failure_streak'] as int?) ?? 0,
      );
}

/// Offline-first mail store.
class MailStore {
  MailStore._(this._db, this._crypto);

  final Database _db;
  final MailCacheCrypto _crypto;

  /// Open or create the single process-wide mail database.
  /// On desktop/test builds, sqflite_common_ffi backs sqflite's API.
  static Future<MailStore> open({String? overridePath}) async {
    final crypto = await MailCacheCrypto.open();
    if (kIsWeb) {
      final webFactory = createDatabaseFactoryFfiWeb(
        noWebWorker: true,
        options: SqfliteFfiWebOptions(
          sqlite3WasmUri: Uri.parse('sqlite3.wasm?v=$_kSqliteWasmVersion'),
        ),
      );
      final db = await webFactory.openDatabase(
        overridePath ?? 'mezaam_mail.db',
        options: OpenDatabaseOptions(
          version: _kSchemaVersion,
          onConfigure: _onConfigure,
          onCreate: _onCreate,
          onUpgrade: _onUpgrade,
        ),
      );
      final store = MailStore._(db, crypto);
      await store._hardenExistingPlaintextRows();
      return store;
    }
    if (_needsFfiInit()) {
      sqfliteFfiInit();
      databaseFactory = databaseFactoryFfi;
    }
    final path = await _mailDatabasePath(
      overridePath: overridePath,
      createDirectory: true,
    );
    final db = await openDatabase(
      path,
      version: _kSchemaVersion,
      onConfigure: _onConfigure,
      onCreate: _onCreate,
      onUpgrade: _onUpgrade,
    );
    final store = MailStore._(db, crypto);
    await store._hardenExistingPlaintextRows();
    return store;
  }

  /// Last-resort cleanup for account disconnect / "forget everything".
  ///
  /// Most callers clear through [clearAllMailData], but Android can keep a
  /// failed FutureProvider around if opening SQLite itself throws. Deleting the
  /// DB files lets privacy actions recover even when the cache provider is in
  /// an error state from a bad PRAGMA, damaged WAL file, or interrupted open.
  static Future<void> deleteLocalDatabaseFiles({String? overridePath}) async {
    if (kIsWeb) {
      final webFactory = createDatabaseFactoryFfiWeb(
        noWebWorker: true,
        options: SqfliteFfiWebOptions(
          sqlite3WasmUri: Uri.parse('sqlite3.wasm?v=$_kSqliteWasmVersion'),
        ),
      );
      await webFactory.deleteDatabase(overridePath ?? 'mezaam_mail.db');
      return;
    }
    if (_needsFfiInit()) {
      sqfliteFfiInit();
      databaseFactory = databaseFactoryFfi;
    }

    final path = await _mailDatabasePath(
      overridePath: overridePath,
      createDirectory: false,
    );
    try {
      await deleteDatabase(path);
    } catch (e) {
      debugPrint('deleteDatabase($path) failed: $e');
    }
    for (final suffix in const ['', '-wal', '-shm', '-journal']) {
      final file = File('$path$suffix');
      try {
        if (await file.exists()) {
          await file.delete();
        }
      } catch (e) {
        debugPrint('mail cache file delete failed (${file.path}): $e');
      }
    }
  }

  static Future<String> _mailDatabasePath({
    String? overridePath,
    required bool createDirectory,
  }) async {
    final dir = overridePath ??
        p.join((await getApplicationSupportDirectory()).path, 'mezaam');
    if (createDirectory) {
      await Directory(dir).create(recursive: true);
    }
    return p.join(dir, 'mail.db');
  }

  static bool _needsFfiInit() {
    // Flutter mobile ships sqflite natively. For desktop + unit tests, we
    // route through the FFI backend.
    if (kIsWeb) return false;
    if (Platform.isAndroid || Platform.isIOS) return false;
    return true;
  }

  static Future<void> _onConfigure(Database db) async {
    if (kIsWeb) return;
    await db.rawQuery('PRAGMA foreign_keys = ON');
    // sqflite treats journal_mode as a result-returning PRAGMA on Android.
    // Running it through execute() throws even when SQLite reports OK, which
    // made disconnect/forget fail while opening the local mail cache.
    await db.rawQuery('PRAGMA journal_mode = WAL');
    await db.rawQuery('PRAGMA synchronous = NORMAL');
  }

  static Future<void> _onCreate(Database db, int version) async {
    await _createV1(db);
    await _createV2(db);
    await _createV3(db);
    await _createV4(db);
    await _createV5(db);
    await _createV6(db);
    await _createV7(db);
    await _createV8(db);
  }

  static Future<void> _onUpgrade(Database db, int from, int to) async {
    // Forward-migration scaffold: each version bump appends its own block.
    if (from < 2) {
      await _createV2(db);
    }
    if (from < 3) {
      await _createV3(db);
    }
    if (from < 4) {
      await _createV4(db);
    }
    if (from < 5) {
      await _createV5(db);
    }
    if (from < 6) {
      await _createV6(db);
    }
    if (from < 7) {
      await _createV7(db);
    }
    if (from < 8) {
      await _createV8(db);
    }
  }

  static Future<void> _createV1(Database db) async {
    await db.execute('''
      CREATE TABLE accounts (
        id           TEXT PRIMARY KEY,
        email        TEXT NOT NULL,
        label        TEXT NOT NULL DEFAULT 'inbox',
        provider     TEXT NOT NULL,
        last_sync_at INTEGER
      );
    ''');

    await db.execute('''
      CREATE TABLE threads (
        id              TEXT PRIMARY KEY,
        account_id      TEXT NOT NULL,
        subject         TEXT NOT NULL DEFAULT '',
        from_domain     TEXT NOT NULL DEFAULT '',
        counterparty    TEXT,
        last_inbound_at INTEGER NOT NULL DEFAULT 0,
        last_outbound_at INTEGER NOT NULL DEFAULT 0,
        unread_count    INTEGER NOT NULL DEFAULT 0,
        FOREIGN KEY (account_id) REFERENCES accounts(id) ON DELETE CASCADE
      );
    ''');
    await db.execute(
      'CREATE INDEX threads_account ON threads(account_id, last_inbound_at DESC);',
    );

    await db.execute('''
      CREATE TABLE messages (
        id               TEXT PRIMARY KEY,
        account_id       TEXT NOT NULL,
        thread_id        TEXT NOT NULL,
        message_uid      TEXT NOT NULL,
        subject          TEXT NOT NULL DEFAULT '',
        body_preview     TEXT NOT NULL DEFAULT '',
        from_address     TEXT NOT NULL DEFAULT '',
        from_domain      TEXT NOT NULL DEFAULT '',
        is_outbound      INTEGER NOT NULL DEFAULT 0,
        unread           INTEGER NOT NULL DEFAULT 1,
        has_attachments  INTEGER NOT NULL DEFAULT 0,
        folder           TEXT NOT NULL DEFAULT 'inbox',
        sent_at          INTEGER NOT NULL DEFAULT 0,
        server_seq       INTEGER NOT NULL DEFAULT 0,
        UNIQUE (account_id, message_uid),
        FOREIGN KEY (account_id) REFERENCES accounts(id) ON DELETE CASCADE,
        FOREIGN KEY (thread_id)  REFERENCES threads(id)  ON DELETE CASCADE
      );
    ''');
    await db.execute(
      'CREATE INDEX messages_thread ON messages(thread_id, sent_at DESC);',
    );
    await db.execute(
      'CREATE INDEX messages_sync   ON messages(account_id, server_seq);',
    );

    await _createOptionalFtsIndex(db);

    await db.execute('''
      CREATE TABLE attachments (
        id             TEXT PRIMARY KEY,
        message_id     TEXT NOT NULL,
        filename       TEXT NOT NULL DEFAULT 'attachment',
        content_type   TEXT NOT NULL DEFAULT 'application/octet-stream',
        size_bytes     INTEGER NOT NULL DEFAULT 0,
        sha256         TEXT NOT NULL,
        cached_path    TEXT,
        last_accessed  INTEGER NOT NULL DEFAULT 0,
        FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE
      );
    ''');
    await db.execute(
      'CREATE INDEX attachments_accessed ON attachments(last_accessed ASC) WHERE cached_path IS NOT NULL;',
    );

    await db.execute('''
      CREATE TABLE sync_cursor (
        account_id       TEXT PRIMARY KEY,
        last_server_seq  INTEGER NOT NULL DEFAULT 0,
        last_pulled_at   INTEGER NOT NULL DEFAULT 0,
        failure_streak   INTEGER NOT NULL DEFAULT 0,
        FOREIGN KEY (account_id) REFERENCES accounts(id) ON DELETE CASCADE
      );
    ''');

    await db.execute('''
      CREATE TABLE outbound_queue (
        id               INTEGER PRIMARY KEY AUTOINCREMENT,
        account_id       TEXT NOT NULL,
        op               TEXT NOT NULL,
        payload          TEXT NOT NULL DEFAULT '{}',
        idempotency_key  TEXT NOT NULL UNIQUE,
        attempts         INTEGER NOT NULL DEFAULT 0,
        last_error       TEXT,
        created_at       INTEGER NOT NULL,
        FOREIGN KEY (account_id) REFERENCES accounts(id) ON DELETE CASCADE
      );
    ''');
    await db.execute(
      'CREATE INDEX outbound_queue_pending ON outbound_queue(account_id, created_at ASC);',
    );
  }

  static Future<void> _createOptionalFtsIndex(Database db) async {
    try {
      // FTS5 is an optimization only. Some Android SQLite builds omit the
      // module, and encrypted token search below is the privacy-preserving
      // primary path anyway. Never let a missing FTS extension block sync.
      await db.execute('''
        CREATE VIRTUAL TABLE messages_fts USING fts5(
          subject,
          body_preview,
          from_address,
          content='messages',
          content_rowid='rowid',
          tokenize = "porter unicode61"
        );
      ''');
      await db.execute('''
        CREATE TRIGGER messages_ai AFTER INSERT ON messages BEGIN
          INSERT INTO messages_fts(rowid, subject, body_preview, from_address)
          VALUES (new.rowid, new.subject, new.body_preview, new.from_address);
        END;
      ''');
      await db.execute('''
        CREATE TRIGGER messages_ad AFTER DELETE ON messages BEGIN
          INSERT INTO messages_fts(messages_fts, rowid, subject, body_preview, from_address)
          VALUES ('delete', old.rowid, old.subject, old.body_preview, old.from_address);
        END;
      ''');
      await db.execute('''
        CREATE TRIGGER messages_au AFTER UPDATE ON messages BEGIN
          INSERT INTO messages_fts(messages_fts, rowid, subject, body_preview, from_address)
          VALUES ('delete', old.rowid, old.subject, old.body_preview, old.from_address);
          INSERT INTO messages_fts(rowid, subject, body_preview, from_address)
          VALUES (new.rowid, new.subject, new.body_preview, new.from_address);
        END;
      ''');
    } catch (e) {
      debugPrint(
          'mail_store: FTS5 unavailable; using encrypted token search only: $e');
    }
  }

  // ── Schema v2: Contact resolution (email-to-person mapping) ─────────────

  static Future<void> _createV2(Database db) async {
    // Person profiles with optional user-defined aliases
    await db.execute('''
      CREATE TABLE contact_profiles (
        person_id      TEXT PRIMARY KEY,
        display_name   TEXT,
        user_alias     TEXT,
        emails         TEXT NOT NULL DEFAULT '[]',
        phone_numbers  TEXT NOT NULL DEFAULT '[]',
        created_at     INTEGER NOT NULL,
        updated_at     INTEGER NOT NULL
      );
    ''');

    // Email hash -> person mapping for fast resolution
    await db.execute('''
      CREATE TABLE email_person_mappings (
        email_hash     TEXT PRIMARY KEY,
        person_id      TEXT NOT NULL,
        source         TEXT NOT NULL DEFAULT 'contact_sync',
        FOREIGN KEY (person_id) REFERENCES contact_profiles(person_id) ON DELETE CASCADE
      );
    ''');
    await db.execute(
      'CREATE INDEX idx_mappings_person ON email_person_mappings(person_id);',
    );

    // Add person resolution columns to messages (nullable - may be unknown)
    await db.execute(
      'ALTER TABLE messages ADD COLUMN person_id TEXT;',
    );
    await db.execute(
      'ALTER TABLE messages ADD COLUMN resolved_display_name TEXT;',
    );
    await db.execute(
      'CREATE INDEX idx_messages_person ON messages(person_id);',
    );

    // Add folder column if not exists (for existing v1 databases)
    try {
      await db.execute(
        "ALTER TABLE messages ADD COLUMN folder TEXT NOT NULL DEFAULT 'inbox';",
      );
    } catch (_) {
      // Column may already exist, ignore error
    }
  }

  // ── Schema v3: Server-derived trust, header, and sender metadata ────────

  static Future<void> _createV3(Database db) async {
    Future<void> addColumn(String sql) async {
      try {
        await db.execute(sql);
      } catch (_) {
        // Existing installs may already have some columns from a dev build.
      }
    }

    await addColumn('ALTER TABLE messages ADD COLUMN from_display TEXT;');
    await addColumn('ALTER TABLE messages ADD COLUMN origin_country TEXT;');
    await addColumn('ALTER TABLE messages ADD COLUMN origin_city TEXT;');
    await addColumn(
      'ALTER TABLE messages ADD COLUMN auth_dkim INTEGER NOT NULL DEFAULT 0;',
    );
    await addColumn(
      'ALTER TABLE messages ADD COLUMN auth_spf INTEGER NOT NULL DEFAULT 0;',
    );
    await addColumn(
      'ALTER TABLE messages ADD COLUMN auth_dmarc INTEGER NOT NULL DEFAULT 0;',
    );
    await addColumn(
      'ALTER TABLE messages ADD COLUMN is_bulk INTEGER NOT NULL DEFAULT 0;',
    );
    await addColumn('ALTER TABLE messages ADD COLUMN list_id TEXT;');
    await addColumn('ALTER TABLE messages ADD COLUMN unsubscribe_url TEXT;');
    await addColumn('ALTER TABLE messages ADD COLUMN in_reply_to TEXT;');
    await addColumn('ALTER TABLE messages ADD COLUMN references_chain TEXT;');
  }

  // Schema v4: durable failed provider actions.
  static Future<void> _createV4(Database db) async {
    await db.execute('''
      CREATE TABLE IF NOT EXISTS outbound_failures (
        id               INTEGER PRIMARY KEY AUTOINCREMENT,
        account_id       TEXT NOT NULL,
        op               TEXT NOT NULL,
        payload          TEXT NOT NULL DEFAULT '{}',
        idempotency_key  TEXT NOT NULL UNIQUE,
        attempts         INTEGER NOT NULL DEFAULT 0,
        error            TEXT NOT NULL,
        created_at       INTEGER NOT NULL,
        failed_at        INTEGER NOT NULL,
        FOREIGN KEY (account_id) REFERENCES accounts(id) ON DELETE CASCADE
      );
    ''');
    await db.execute(
      'CREATE INDEX IF NOT EXISTS outbound_failures_recent ON outbound_failures(failed_at DESC);',
    );
  }

  // Schema v5: constrained mail tasks (reminders and follow-ups only).
  static Future<void> _createV5(Database db) async {
    await db.execute('''
      CREATE TABLE IF NOT EXISTS mail_tasks (
        id               TEXT PRIMARY KEY,
        account_id       TEXT NOT NULL,
        message_id       TEXT NOT NULL,
        thread_id        TEXT NOT NULL,
        task_type        TEXT NOT NULL CHECK (task_type IN ('reminder', 'follow_up')),
        title            TEXT NOT NULL,
        note             TEXT NOT NULL DEFAULT '',
        source_subject   TEXT NOT NULL DEFAULT '',
        source_from      TEXT NOT NULL DEFAULT '',
        due_at           INTEGER NOT NULL,
        status           TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'done', 'cancelled')),
        created_at       INTEGER NOT NULL,
        updated_at       INTEGER NOT NULL,
        FOREIGN KEY (account_id) REFERENCES accounts(id) ON DELETE CASCADE,
        FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE
      );
    ''');
    await db.execute(
      "CREATE INDEX IF NOT EXISTS mail_tasks_open_due ON mail_tasks(status, due_at, created_at) WHERE status = 'open';",
    );
    await db.execute(
      'CREATE INDEX IF NOT EXISTS mail_tasks_source ON mail_tasks(message_id, thread_id);',
    );
  }

  // Schema v6: field-level encryption plus keyed searchable tokens.
  static Future<void> _createV6(Database db) async {
    await db.execute('''
      CREATE TABLE IF NOT EXISTS message_search_tokens (
        message_id TEXT NOT NULL,
        token      TEXT NOT NULL,
        PRIMARY KEY (message_id, token),
        FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE
      );
    ''');
    await db.execute(
      'CREATE INDEX IF NOT EXISTS message_search_tokens_token ON message_search_tokens(token);',
    );
  }

  // Schema v7: user-editable relationship facts with provenance.
  static Future<void> _createV7(Database db) async {
    await db.execute('''
      CREATE TABLE IF NOT EXISTS relationship_facts (
        id                TEXT PRIMARY KEY,
        person_key        TEXT NOT NULL,
        label             TEXT NOT NULL,
        value             TEXT NOT NULL,
        source            TEXT NOT NULL DEFAULT 'user',
        source_message_id TEXT,
        source_thread_id  TEXT,
        confidence        REAL NOT NULL DEFAULT 1.0,
        created_at        INTEGER NOT NULL,
        updated_at        INTEGER NOT NULL,
        deleted_at        INTEGER,
        FOREIGN KEY (source_message_id) REFERENCES messages(id) ON DELETE SET NULL
      );
    ''');
    await db.execute(
      'CREATE INDEX IF NOT EXISTS relationship_facts_person ON relationship_facts(person_key, deleted_at, updated_at DESC);',
    );
  }

  // Schema v8: canonical mail intelligence.
  //
  // These tables are the single app-side contract for command center,
  // briefing, digest, relationships, projects and search. Keep the gotchas
  // explicit here: role accounts are not people, list mail is not personal,
  // and "needs me" requires cited evidence that the user owes an action.
  static Future<void> _createV8(Database db) async {
    await db.execute('''
      CREATE TABLE IF NOT EXISTS mail_classifications (
        message_id         TEXT PRIMARY KEY,
        thread_id          TEXT NOT NULL,
        account_id         TEXT NOT NULL,
        source_hash        TEXT NOT NULL,
        classifier_version TEXT NOT NULL,
        category           TEXT NOT NULL,
        action_state       TEXT NOT NULL,
        urgency            TEXT NOT NULL DEFAULT 'normal',
        importance_score   INTEGER NOT NULL DEFAULT 0,
        confidence         REAL NOT NULL DEFAULT 0.0,
        reason_codes_json  TEXT NOT NULL DEFAULT '[]',
        evidence_json      TEXT NOT NULL DEFAULT '[]',
        citations_json     TEXT NOT NULL DEFAULT '[]',
        updated_at         INTEGER NOT NULL,
        FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE
      );
    ''');
    await db.execute(
      'CREATE INDEX IF NOT EXISTS mail_classifications_action ON mail_classifications(action_state, importance_score DESC, updated_at DESC);',
    );
    await db.execute(
      'CREATE INDEX IF NOT EXISTS mail_classifications_category ON mail_classifications(category, updated_at DESC);',
    );

    await db.execute('''
      CREATE TABLE IF NOT EXISTS sender_identities (
        sender_key          TEXT PRIMARY KEY,
        email               TEXT NOT NULL DEFAULT '',
        display_name        TEXT NOT NULL DEFAULT '',
        domain              TEXT NOT NULL DEFAULT '',
        identity_kind       TEXT NOT NULL,
        canonical_entity_id TEXT,
        role_type           TEXT NOT NULL DEFAULT 'none',
        confidence          REAL NOT NULL DEFAULT 0.0,
        reason_codes_json   TEXT NOT NULL DEFAULT '[]',
        updated_at          INTEGER NOT NULL
      );
    ''');
    await db.execute(
      'CREATE INDEX IF NOT EXISTS sender_identities_kind ON sender_identities(identity_kind, domain);',
    );

    await db.execute('''
      CREATE TABLE IF NOT EXISTS thread_states (
        thread_id                  TEXT PRIMARY KEY,
        account_id                 TEXT NOT NULL,
        source_hash                TEXT NOT NULL,
        classifier_version         TEXT NOT NULL,
        open_loop_owner            TEXT NOT NULL DEFAULT 'none',
        request_type               TEXT NOT NULL DEFAULT 'none',
        resolved_state             TEXT NOT NULL DEFAULT 'none',
        due_at                     INTEGER,
        latest_message_at          INTEGER NOT NULL DEFAULT 0,
        latest_evidence_message_id TEXT,
        evidence_json              TEXT NOT NULL DEFAULT '[]',
        confidence                 REAL NOT NULL DEFAULT 0.0,
        updated_at                 INTEGER NOT NULL,
        FOREIGN KEY (thread_id) REFERENCES threads(id) ON DELETE CASCADE,
        FOREIGN KEY (latest_evidence_message_id) REFERENCES messages(id) ON DELETE SET NULL
      );
    ''');
    await db.execute(
      'CREATE INDEX IF NOT EXISTS thread_states_owner ON thread_states(open_loop_owner, updated_at DESC);',
    );

    await db.execute('''
      CREATE TABLE IF NOT EXISTS relationship_profiles (
        entity_id       TEXT PRIMARY KEY,
        entity_kind     TEXT NOT NULL,
        label           TEXT NOT NULL DEFAULT '',
        email           TEXT NOT NULL DEFAULT '',
        domain          TEXT NOT NULL DEFAULT '',
        closeness       REAL NOT NULL DEFAULT 0.0,
        reciprocity     REAL NOT NULL DEFAULT 0.0,
        tone            TEXT NOT NULL DEFAULT 'unknown',
        message_count   INTEGER NOT NULL DEFAULT 0,
        open_count      INTEGER NOT NULL DEFAULT 0,
        last_seen_at    INTEGER NOT NULL DEFAULT 0,
        citations_json  TEXT NOT NULL DEFAULT '[]',
        updated_at      INTEGER NOT NULL
      );
    ''');
    await db.execute(
      "CREATE INDEX IF NOT EXISTS relationship_profiles_people ON relationship_profiles(entity_kind, closeness DESC, last_seen_at DESC) WHERE entity_kind = 'person';",
    );

    await db.execute('''
      CREATE TABLE IF NOT EXISTS project_clusters (
        project_id       TEXT PRIMARY KEY,
        label            TEXT NOT NULL DEFAULT '',
        status           TEXT NOT NULL DEFAULT 'candidate',
        confidence       REAL NOT NULL DEFAULT 0.0,
        message_count    INTEGER NOT NULL DEFAULT 0,
        last_seen_at     INTEGER NOT NULL DEFAULT 0,
        participants_json TEXT NOT NULL DEFAULT '[]',
        citations_json   TEXT NOT NULL DEFAULT '[]',
        updated_at       INTEGER NOT NULL
      );
    ''');
    await db.execute(
      'CREATE INDEX IF NOT EXISTS project_clusters_active ON project_clusters(status, last_seen_at DESC);',
    );

    await db.execute('''
      CREATE TABLE IF NOT EXISTS classification_feedback (
        id             TEXT PRIMARY KEY,
        message_id     TEXT,
        thread_id      TEXT,
        feedback_type  TEXT NOT NULL,
        payload_json   TEXT NOT NULL DEFAULT '{}',
        applied_locally INTEGER NOT NULL DEFAULT 0,
        created_at     INTEGER NOT NULL,
        synced_at      INTEGER,
        FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE SET NULL
      );
    ''');
  }

  // ── Accounts ───────────────────────────────────────────────────────────

  Future<void> upsertAccount(MailAccount a) async {
    await _db.insert(
      'accounts',
      _protectedAccountRow(a),
      conflictAlgorithm: ConflictAlgorithm.replace,
    );
  }

  Map<String, Object?> _protectedAccountRow(MailAccount a) {
    final row = a.toRow();
    row['email'] = _crypto.protect(a.email);
    row['label'] = _crypto.protect(a.label);
    return row;
  }

  MailAccount _accountFromRow(Map<String, Object?> row) {
    final copy = Map<String, Object?>.from(row);
    copy['email'] = _crypto.unprotect(copy['email']);
    copy['label'] = _crypto.unprotect(copy['label']);
    return MailAccount.fromRow(copy);
  }

  Future<List<MailAccount>> listAccounts() async {
    final rows = await _db.query('accounts', orderBy: 'id ASC');
    final accounts = rows.map(_accountFromRow).toList();
    accounts.sort((a, b) => a.email.compareTo(b.email));
    return accounts;
  }

  /// Remove every locally cached mailbox artifact. Used by disconnect and
  /// forget-everything flows after the gateway has stopped provider sync.
  Future<void> clearAllMailData() async {
    await _db.transaction((txn) async {
      await txn.delete('classification_feedback');
      await txn.delete('project_clusters');
      await txn.delete('relationship_profiles');
      await txn.delete('thread_states');
      await txn.delete('sender_identities');
      await txn.delete('mail_classifications');
      await txn.delete('outbound_queue');
      await txn.delete('outbound_failures');
      await txn.delete('mail_tasks');
      await txn.delete('relationship_facts');
      await txn.delete('attachments');
      await txn.delete('message_search_tokens');
      await txn.delete('messages');
      await txn.delete('threads');
      await txn.delete('sync_cursor');
      await txn.delete('email_person_mappings');
      await txn.delete('contact_profiles');
      await txn.delete('accounts');
    });
  }

  Future<void> markAccountSynced({
    required String accountId,
    required int nowMs,
  }) async {
    await _db.update(
      'accounts',
      {'last_sync_at': nowMs},
      where: 'id = ?',
      whereArgs: [accountId],
    );
  }

  // ── Messages ───────────────────────────────────────────────────────────

  Future<void> _ensureThread(DatabaseExecutor db, MessageEnvelope m) async {
    await db.insert(
      'threads',
      {
        'id': m.threadId,
        'account_id': m.accountId,
        'subject': _crypto.protect(m.subject),
        'from_domain': m.fromDomain,
        'counterparty': _crypto.protect(m.fromAddress),
        'last_inbound_at': m.isOutbound ? 0 : m.sentAtMs,
        'last_outbound_at': m.isOutbound ? m.sentAtMs : 0,
        'unread_count': m.unread ? 1 : 0,
      },
      conflictAlgorithm: ConflictAlgorithm.ignore,
    );
  }

  Map<String, Object?> _protectedMessageRow(MessageEnvelope m) {
    final row = m.toRow();
    for (final key in const [
      'subject',
      'body_preview',
      'from_address',
      'from_display',
      'resolved_display_name',
    ]) {
      final value = row[key] as String?;
      if (value != null && value.isNotEmpty) {
        row[key] = _crypto.protect(value);
      }
    }
    return row;
  }

  MessageEnvelope _messageFromRow(Map<String, Object?> row) {
    final copy = Map<String, Object?>.from(row);
    for (final key in const [
      'subject',
      'body_preview',
      'from_address',
      'from_display',
      'resolved_display_name',
    ]) {
      if (copy[key] != null) copy[key] = _crypto.unprotect(copy[key]);
    }
    return MessageEnvelope.fromRow(copy);
  }

  MailIntelligenceInput _intelligenceInput(MessageEnvelope m) {
    return MailIntelligenceInput(
      id: m.id,
      accountId: m.accountId,
      threadId: m.threadId,
      subject: m.subject,
      bodyPreview: m.bodyPreview,
      fromAddress: m.fromAddress,
      fromDomain: m.fromDomain,
      fromDisplay: m.fromDisplay,
      isOutbound: m.isOutbound,
      unread: m.unread,
      folder: m.folder,
      sentAtMs: m.sentAtMs,
      serverSeq: m.serverSeq,
      personId: m.personId,
      resolvedDisplayName: m.resolvedDisplayName,
      authDkim: m.authDkim,
      authSpf: m.authSpf,
      authDmarc: m.authDmarc,
      isBulk: m.isBulk,
      listId: m.listId,
      unsubscribeUrl: m.unsubscribeUrl,
    );
  }

  String _senderKeyFor(String email) {
    final normalized = EmailHasher.normalize(email);
    return normalized.isEmpty ? '' : EmailHasher.hash(normalized);
  }

  String _protectJson(Object value) => _crypto.protect(jsonEncode(value));

  List<String> _stringListFromJson(Object? raw) {
    final text = _crypto.unprotect(raw);
    final decoded = jsonDecode(text.isEmpty ? '[]' : text);
    if (decoded is! List) return const [];
    return decoded.map((v) => v.toString()).toList(growable: false);
  }

  List<Map<String, Object?>> _mapListFromJson(Object? raw) {
    final text = _crypto.unprotect(raw);
    final decoded = jsonDecode(text.isEmpty ? '[]' : text);
    if (decoded is! List) return const [];
    return decoded
        .whereType<Map<Object?, Object?>>()
        .map((m) => m.map((key, value) => MapEntry(key.toString(), value)))
        .toList(growable: false);
  }

  MailClassification _classificationFromRow(Map<String, Object?> row) {
    return MailClassification(
      messageId: row['message_id']! as String,
      threadId: row['thread_id']! as String,
      accountId: row['account_id']! as String,
      sourceHash: row['source_hash']! as String,
      classifierVersion: row['classifier_version']! as String,
      category: row['category']! as String,
      actionState: row['action_state']! as String,
      urgency: row['urgency']! as String,
      importanceScore: row['importance_score']! as int,
      confidence: (row['confidence'] as num).toDouble(),
      reasonCodes: _stringListFromJson(row['reason_codes_json']),
      evidence: _stringListFromJson(row['evidence_json']),
      citations: _mapListFromJson(row['citations_json']),
      updatedAtMs: row['updated_at']! as int,
    );
  }

  SenderIdentity _senderIdentityFromRow(Map<String, Object?> row) {
    return SenderIdentity(
      senderKey: row['sender_key']! as String,
      email: _crypto.unprotect(row['email']),
      displayName: _crypto.unprotect(row['display_name']),
      domain: row['domain']! as String,
      identityKind: row['identity_kind']! as String,
      canonicalEntityId: row['canonical_entity_id'] as String?,
      roleType: row['role_type']! as String,
      confidence: (row['confidence'] as num).toDouble(),
      reasonCodes: _stringListFromJson(row['reason_codes_json']),
      updatedAtMs: row['updated_at']! as int,
    );
  }

  ThreadState _threadStateFromRow(Map<String, Object?> row) {
    return ThreadState(
      threadId: row['thread_id']! as String,
      accountId: row['account_id']! as String,
      sourceHash: row['source_hash']! as String,
      classifierVersion: row['classifier_version']! as String,
      openLoopOwner: row['open_loop_owner']! as String,
      requestType: row['request_type']! as String,
      resolvedState: row['resolved_state']! as String,
      dueAtMs: row['due_at'] as int?,
      latestMessageAtMs: row['latest_message_at'] as int? ?? 0,
      latestEvidenceMessageId: row['latest_evidence_message_id'] as String?,
      evidence: _stringListFromJson(row['evidence_json']),
      confidence: (row['confidence'] as num).toDouble(),
      updatedAtMs: row['updated_at']! as int,
    );
  }

  Future<void> _replaceSearchTokens(
    DatabaseExecutor db,
    MessageEnvelope m,
  ) async {
    final tokens = _crypto.searchTokens([
      m.subject,
      m.bodyPreview,
      m.fromAddress,
      m.fromDisplay ?? '',
      m.resolvedDisplayName ?? '',
      m.fromDomain,
    ]);
    await db.delete(
      'message_search_tokens',
      where: 'message_id = ?',
      whereArgs: [m.id],
    );
    for (final token in tokens) {
      await db.insert(
        'message_search_tokens',
        {'message_id': m.id, 'token': token},
        conflictAlgorithm: ConflictAlgorithm.ignore,
      );
    }
  }

  Future<void> _upsertMailIntelligence(
    DatabaseExecutor db,
    MessageEnvelope m,
    int nowMs,
  ) async {
    final senderKey = _senderKeyFor(m.fromAddress);
    if (senderKey.isEmpty) return;
    final result = classifyMailIntelligence(
      _intelligenceInput(m),
      senderKey: senderKey,
      nowMs: nowMs,
    );
    final existing = await db.query(
      'mail_classifications',
      columns: const ['source_hash', 'classifier_version'],
      where: 'message_id = ?',
      whereArgs: [m.id],
      limit: 1,
    );
    if (existing.isNotEmpty &&
        existing.first['source_hash'] == result.classification.sourceHash &&
        existing.first['classifier_version'] ==
            result.classification.classifierVersion) {
      return;
    }

    final c = result.classification;
    await db.insert(
      'mail_classifications',
      {
        'message_id': c.messageId,
        'thread_id': c.threadId,
        'account_id': c.accountId,
        'source_hash': c.sourceHash,
        'classifier_version': c.classifierVersion,
        'category': c.category,
        'action_state': c.actionState,
        'urgency': c.urgency,
        'importance_score': c.importanceScore,
        'confidence': c.confidence,
        'reason_codes_json': _protectJson(c.reasonCodes),
        'evidence_json': _protectJson(c.evidence),
        'citations_json': _protectJson(c.citations),
        'updated_at': c.updatedAtMs,
      },
      conflictAlgorithm: ConflictAlgorithm.replace,
    );

    final s = result.senderIdentity;
    await db.insert(
      'sender_identities',
      {
        'sender_key': s.senderKey,
        'email': _crypto.protect(s.email),
        'display_name': _crypto.protect(s.displayName),
        'domain': s.domain,
        'identity_kind': s.identityKind,
        'canonical_entity_id': s.canonicalEntityId,
        'role_type': s.roleType,
        'confidence': s.confidence,
        'reason_codes_json': _protectJson(s.reasonCodes),
        'updated_at': s.updatedAtMs,
      },
      conflictAlgorithm: ConflictAlgorithm.replace,
    );

    final t = result.threadState;
    final existingThreadState = await db.query(
      'thread_states',
      columns: const ['latest_message_at'],
      where: 'thread_id = ?',
      whereArgs: [t.threadId],
      limit: 1,
    );
    final existingLatestAt = existingThreadState.isEmpty
        ? -1
        : existingThreadState.first['latest_message_at'] as int? ?? -1;
    if (t.latestMessageAtMs >= existingLatestAt) {
      await db.insert(
        'thread_states',
        {
          'thread_id': t.threadId,
          'account_id': t.accountId,
          'source_hash': t.sourceHash,
          'classifier_version': t.classifierVersion,
          'open_loop_owner': t.openLoopOwner,
          'request_type': t.requestType,
          'resolved_state': t.resolvedState,
          'due_at': t.dueAtMs,
          'latest_message_at': t.latestMessageAtMs,
          'latest_evidence_message_id': t.latestEvidenceMessageId,
          'evidence_json': _protectJson(t.evidence),
          'confidence': t.confidence,
          'updated_at': t.updatedAtMs,
        },
        conflictAlgorithm: ConflictAlgorithm.replace,
      );
    }

    final relationship = result.relationshipProfile;
    if (relationship != null) {
      await _mergeRelationshipProfile(db, relationship);
    }
    final project = result.projectCluster;
    if (project != null) {
      await _mergeProjectCluster(db, project);
    }
  }

  Future<void> _mergeRelationshipProfile(
    DatabaseExecutor db,
    MailRelationshipProfile profile,
  ) async {
    final existing = await db.query(
      'relationship_profiles',
      where: 'entity_id = ?',
      whereArgs: [profile.entityId],
      limit: 1,
    );
    var messageCount = profile.messageCount;
    var openCount = profile.openCount;
    var citations = profile.citations;
    if (existing.isNotEmpty) {
      final row = existing.first;
      citations = [
        ..._mapListFromJson(row['citations_json']),
        ...profile.citations,
      ];
    }
    citations = _uniqueCitations(citations).take(8).toList(growable: false);
    messageCount = citations.length;
    openCount = citations.where((c) => c['unread'] == true).length;
    final lastSeenAt = _latestCitationSentAt(citations, profile.lastSeenMs);
    await db.insert(
      'relationship_profiles',
      {
        'entity_id': profile.entityId,
        'entity_kind': profile.entityKind,
        'label': _crypto.protect(profile.label),
        'email': _crypto.protect(profile.email),
        'domain': profile.domain,
        'closeness': profile.closeness,
        'reciprocity': profile.reciprocity,
        'tone': profile.tone,
        'message_count': messageCount,
        'open_count': openCount,
        'last_seen_at': lastSeenAt,
        'citations_json': _protectJson(citations),
        'updated_at': profile.updatedAtMs,
      },
      conflictAlgorithm: ConflictAlgorithm.replace,
    );
  }

  Future<void> _mergeProjectCluster(
    DatabaseExecutor db,
    ProjectCluster project,
  ) async {
    final existing = await db.query(
      'project_clusters',
      where: 'project_id = ?',
      whereArgs: [project.projectId],
      limit: 1,
    );
    var messageCount = project.messageCount;
    var participants = project.participants;
    var citations = project.citations;
    if (existing.isNotEmpty) {
      final row = existing.first;
      participants = {
        ..._stringListFromJson(row['participants_json']),
        ...project.participants,
      }.toList(growable: false);
      citations = [
        ..._mapListFromJson(row['citations_json']),
        ...project.citations,
      ];
    }
    citations = _uniqueCitations(citations).take(8).toList(growable: false);
    messageCount = citations.length;
    final lastSeenAt = _latestCitationSentAt(citations, project.lastSeenMs);
    await db.insert(
      'project_clusters',
      {
        'project_id': project.projectId,
        'label': _crypto.protect(project.label),
        'status': messageCount >= 2 ? 'active' : project.status,
        'confidence': project.confidence,
        'message_count': messageCount,
        'last_seen_at': lastSeenAt,
        'participants_json': _protectJson(participants),
        'citations_json': _protectJson(citations),
        'updated_at': project.updatedAtMs,
      },
      conflictAlgorithm: ConflictAlgorithm.replace,
    );
  }

  List<Map<String, Object?>> _uniqueCitations(
    List<Map<String, Object?>> citations,
  ) {
    final byMessage = <String, Map<String, Object?>>{};
    for (final citation in citations) {
      final id = citation['message_id']?.toString() ?? '';
      if (id.isEmpty) continue;
      byMessage[id] = citation;
    }
    final out = byMessage.values.toList(growable: false);
    out.sort((a, b) {
      final aSent = a['sent_at'] is int ? a['sent_at']! as int : 0;
      final bSent = b['sent_at'] is int ? b['sent_at']! as int : 0;
      return bSent.compareTo(aSent);
    });
    return out;
  }

  int _latestCitationSentAt(
    List<Map<String, Object?>> citations,
    int fallback,
  ) {
    var latest = fallback;
    for (final citation in citations) {
      final sentAt = citation['sent_at'];
      if (sentAt is int && sentAt > latest) latest = sentAt;
    }
    return latest;
  }

  Future<void> _hardenExistingPlaintextRows() async {
    final rows = await _db.query('messages');
    await _db.transaction((txn) async {
      for (final row in rows) {
        final env = _messageFromRow(row);
        if (!_crypto.isProtected(row['subject']) ||
            !_crypto.isProtected(row['body_preview']) ||
            !_crypto.isProtected(row['from_address'])) {
          await txn.update(
            'messages',
            _protectedMessageRow(env),
            where: 'id = ?',
            whereArgs: [env.id],
          );
        }
        await _replaceSearchTokens(txn, env);
      }
      for (final row in await txn.query('accounts')) {
        final account = _accountFromRow(row);
        if (!_crypto.isProtected(row['email']) ||
            !_crypto.isProtected(row['label'])) {
          await txn.update(
            'accounts',
            _protectedAccountRow(account),
            where: 'id = ?',
            whereArgs: [account.id],
          );
        }
      }
      try {
        await txn.execute(
          "INSERT INTO messages_fts(messages_fts) VALUES('rebuild')",
        );
      } catch (_) {
        // Optional FTS may be absent on Android. Encrypted token search is
        // rebuilt above and remains the source of truth.
      }

      for (final row in await txn.query('outbound_queue')) {
        if (!_crypto.isProtected(row['payload'])) {
          await txn.update(
            'outbound_queue',
            {'payload': _crypto.protect((row['payload'] as String?) ?? '{}')},
            where: 'id = ?',
            whereArgs: [row['id']],
          );
        }
      }
      for (final row in await txn.query('outbound_failures')) {
        final update = <String, Object?>{};
        if (!_crypto.isProtected(row['payload'])) {
          update['payload'] =
              _crypto.protect((row['payload'] as String?) ?? '{}');
        }
        if (!_crypto.isProtected(row['error'])) {
          update['error'] = _crypto.protect((row['error'] as String?) ?? '');
        }
        if (update.isNotEmpty) {
          await txn.update(
            'outbound_failures',
            update,
            where: 'id = ?',
            whereArgs: [row['id']],
          );
        }
      }
      for (final row in await txn.query('attachments')) {
        if (!_crypto.isProtected(row['filename'])) {
          await txn.update(
            'attachments',
            {'filename': _crypto.protect((row['filename'] as String?) ?? '')},
            where: 'id = ?',
            whereArgs: [row['id']],
          );
        }
      }
      for (final row in await txn.query('threads')) {
        final update = <String, Object?>{};
        if (!_crypto.isProtected(row['subject'])) {
          update['subject'] =
              _crypto.protect((row['subject'] as String?) ?? '');
        }
        if (!_crypto.isProtected(row['counterparty'])) {
          update['counterparty'] =
              _crypto.protect((row['counterparty'] as String?) ?? '');
        }
        if (update.isNotEmpty) {
          await txn.update(
            'threads',
            update,
            where: 'id = ?',
            whereArgs: [row['id']],
          );
        }
      }
      for (final row in await txn.query('mail_tasks')) {
        final task = _taskFromRow(row);
        await txn.update(
          'mail_tasks',
          _protectedTaskRow(task),
          where: 'id = ?',
          whereArgs: [task.id],
        );
      }
      for (final row in await txn.query('contact_profiles')) {
        final profile = _contactFromRow(row);
        await txn.update(
          'contact_profiles',
          _protectedContactRow(profile),
          where: 'person_id = ?',
          whereArgs: [profile.personId],
        );
      }
      for (final row in await txn.query('relationship_facts')) {
        final fact = _relationshipFactFromRow(row);
        await txn.update(
          'relationship_facts',
          _protectedRelationshipFactRow(fact),
          where: 'id = ?',
          whereArgs: [fact.id],
        );
      }
    });
  }

  Future<void> upsertMessage(MessageEnvelope m) async {
    await _db.transaction((txn) async {
      await _ensureThread(txn, m);
      await txn.insert(
        'messages',
        _protectedMessageRow(m),
        conflictAlgorithm: ConflictAlgorithm.replace,
      );
      await _replaceSearchTokens(txn, m);
      await _upsertMailIntelligence(
        txn,
        m,
        DateTime.now().millisecondsSinceEpoch,
      );
    });
  }

  /// Bulk upsert inside a single transaction — used by the sync engine to
  /// apply a delta batch. Atomic: either all rows land or none do.
  Future<void> upsertMessages(List<MessageEnvelope> batch) async {
    if (batch.isEmpty) return;
    await _db.transaction((txn) async {
      for (final m in batch) {
        await _ensureThread(txn, m);
        await txn.insert(
          'messages',
          _protectedMessageRow(m),
          conflictAlgorithm: ConflictAlgorithm.replace,
        );
        await _replaceSearchTokens(txn, m);
        await _upsertMailIntelligence(
          txn,
          m,
          DateTime.now().millisecondsSinceEpoch,
        );
      }
    });
  }

  /// Atomic sync transaction — applies a full delta batch (messages + attachments)
  /// and advances the sync cursor in a single transaction. Prevents inconsistent
  /// state if the app crashes mid-sync.
  Future<void> applySyncBatch({
    required String accountId,
    required List<MessageEnvelope> messages,
    required List<AttachmentMeta> attachments,
    required int newServerSeq,
    required int nowMs,
  }) async {
    await _db.transaction((txn) async {
      // 1. Upsert all messages
      for (final m in messages) {
        await _ensureThread(txn, m);
        await txn.insert(
          'messages',
          _protectedMessageRow(m),
          conflictAlgorithm: ConflictAlgorithm.replace,
        );
        await _replaceSearchTokens(txn, m);
        await _upsertMailIntelligence(txn, m, nowMs);
      }
      // 2. Upsert all attachments
      for (final a in attachments) {
        await txn.insert(
          'attachments',
          _protectedAttachmentRow(a),
          conflictAlgorithm: ConflictAlgorithm.replace,
        );
      }
      // 3. Advance sync cursor
      await txn.insert(
        'sync_cursor',
        {
          'account_id': accountId,
          'last_server_seq': newServerSeq,
          'last_pulled_at': nowMs,
          'failure_streak': 0,
        },
        conflictAlgorithm: ConflictAlgorithm.replace,
      );
      await txn.update(
        'accounts',
        {'last_sync_at': nowMs},
        where: 'id = ?',
        whereArgs: [accountId],
      );
    });
  }

  Future<List<MessageEnvelope>> listInboxByAccount(
    String accountId, {
    int limit = 50,
    int offset = 0,
  }) async {
    final rows = await _db.query(
      'messages',
      where: 'account_id = ? AND is_outbound = 0',
      whereArgs: [accountId],
      orderBy: 'sent_at DESC',
      limit: limit,
      offset: offset,
    );
    return rows.map(_messageFromRow).toList(growable: false);
  }

  /// Recent cached messages, optionally across every connected account.
  Future<List<MessageEnvelope>> listRecentMessages({
    String? accountId,
    int limit = 200,
    bool includeOutbound = true,
  }) async {
    final where = <String>[];
    final args = <Object?>[];
    if (accountId != null) {
      where.add('account_id = ?');
      args.add(accountId);
    }
    if (!includeOutbound) {
      where.add('is_outbound = 0');
    }
    final rows = await _db.query(
      'messages',
      where: where.isEmpty ? null : where.join(' AND '),
      whereArgs: args.isEmpty ? null : args,
      orderBy: 'sent_at DESC',
      limit: limit,
    );
    return rows.map(_messageFromRow).toList(growable: false);
  }

  Future<void> ensureIntelligenceForMessages(
    List<MessageEnvelope> messages, {
    int? nowMs,
  }) async {
    if (messages.isEmpty) return;
    final stamp = nowMs ?? DateTime.now().millisecondsSinceEpoch;
    await _db.transaction((txn) async {
      for (final message in messages) {
        await _upsertMailIntelligence(txn, message, stamp);
      }
    });
  }

  Future<List<ClassifiedMessage<MessageEnvelope>>> classifiedMessages({
    String? actionState,
    String? category,
    bool needsUserOnly = false,
    int limit = 200,
  }) async {
    if (needsUserOnly) {
      return _classifiedNeedsUserMessages(limit: limit);
    }
    final where = <String>[];
    final args = <Object?>[];
    if (actionState != null) {
      where.add('action_state = ?');
      args.add(actionState);
    }
    if (category != null) {
      where.add('category = ?');
      args.add(category);
    }
    final classificationRows = await _db.query(
      'mail_classifications',
      where: where.isEmpty ? null : where.join(' AND '),
      whereArgs: args.isEmpty ? null : args,
      orderBy: 'importance_score DESC, updated_at DESC',
      limit: limit,
    );
    final out = <ClassifiedMessage<MessageEnvelope>>[];
    for (final row in classificationRows) {
      final messageRows = await _db.query(
        'messages',
        where: 'id = ?',
        whereArgs: [row['message_id']],
        limit: 1,
      );
      if (messageRows.isEmpty) continue;
      final message = _messageFromRow(messageRows.first);
      final threadRows = await _db.query(
        'thread_states',
        where: 'thread_id = ?',
        whereArgs: [message.threadId],
        limit: 1,
      );
      final threadState =
          threadRows.isEmpty ? null : _threadStateFromRow(threadRows.first);
      if (needsUserOnly && threadState?.openLoopOwner != 'user') continue;
      final senderRows = await _db.query(
        'sender_identities',
        where: 'sender_key = ?',
        whereArgs: [_senderKeyFor(message.fromAddress)],
        limit: 1,
      );
      out.add(ClassifiedMessage<MessageEnvelope>(
        envelope: message,
        classification: _classificationFromRow(row),
        senderIdentity: senderRows.isEmpty
            ? null
            : _senderIdentityFromRow(senderRows.first),
        threadState: threadState,
      ));
    }
    return out;
  }

  Future<List<ClassifiedMessage<MessageEnvelope>>>
      _classifiedNeedsUserMessages({
    required int limit,
  }) async {
    final threadRows = await _db.query(
      'thread_states',
      where:
          "open_loop_owner = 'user' AND latest_evidence_message_id IS NOT NULL",
      orderBy: 'latest_message_at DESC, updated_at DESC',
      limit: limit,
    );
    final out = <ClassifiedMessage<MessageEnvelope>>[];
    for (final threadRow in threadRows) {
      final messageId = threadRow['latest_evidence_message_id'] as String?;
      if (messageId == null || messageId.isEmpty) continue;
      final messageRows = await _db.query(
        'messages',
        where: 'id = ? AND folder = ?',
        whereArgs: [messageId, 'inbox'],
        limit: 1,
      );
      if (messageRows.isEmpty) continue;
      final classificationRows = await _db.query(
        'mail_classifications',
        where: 'message_id = ? AND action_state = ?',
        whereArgs: [messageId, 'needs_user'],
        limit: 1,
      );
      if (classificationRows.isEmpty) continue;
      final message = _messageFromRow(messageRows.first);
      final senderRows = await _db.query(
        'sender_identities',
        where: 'sender_key = ?',
        whereArgs: [_senderKeyFor(message.fromAddress)],
        limit: 1,
      );
      out.add(ClassifiedMessage<MessageEnvelope>(
        envelope: message,
        classification: _classificationFromRow(classificationRows.first),
        senderIdentity: senderRows.isEmpty
            ? null
            : _senderIdentityFromRow(senderRows.first),
        threadState: _threadStateFromRow(threadRow),
      ));
    }
    return out;
  }

  Future<int> countClassifiedMessages({
    String? actionState,
    bool needsUserOnly = false,
  }) async {
    if (needsUserOnly) {
      final rows = await _db.rawQuery(
        '''
        SELECT COUNT(*) AS c
        FROM thread_states ts
        JOIN mail_classifications mc
          ON mc.message_id = ts.latest_evidence_message_id
         AND mc.action_state = 'needs_user'
        JOIN messages m
          ON m.id = ts.latest_evidence_message_id
         AND m.folder = 'inbox'
        WHERE ts.open_loop_owner = 'user'
        ''',
      );
      return (rows.first['c'] as int?) ?? 0;
    }
    final where = actionState == null ? null : 'action_state = ?';
    final whereArgs = actionState == null ? null : <Object?>[actionState];
    final rows = await _db.query(
      'mail_classifications',
      columns: const ['COUNT(*) AS c'],
      where: where,
      whereArgs: whereArgs,
    );
    return (rows.first['c'] as int?) ?? 0;
  }

  Future<List<MailRelationshipProfile>> listRelationshipProfiles({
    int limit = 50,
  }) async {
    final rows = await _db.query(
      'relationship_profiles',
      where: "entity_kind = 'person'",
      orderBy: 'closeness DESC, last_seen_at DESC',
      limit: limit,
    );
    return rows.map((row) {
      return MailRelationshipProfile(
        entityId: row['entity_id']! as String,
        entityKind: row['entity_kind']! as String,
        label: _crypto.unprotect(row['label']),
        email: _crypto.unprotect(row['email']),
        domain: row['domain']! as String,
        closeness: (row['closeness'] as num).toDouble(),
        reciprocity: (row['reciprocity'] as num).toDouble(),
        tone: row['tone']! as String,
        messageCount: row['message_count']! as int,
        openCount: row['open_count']! as int,
        lastSeenMs: row['last_seen_at']! as int,
        citations: _mapListFromJson(row['citations_json']),
        updatedAtMs: row['updated_at']! as int,
      );
    }).toList(growable: false);
  }

  Future<List<ProjectCluster>> listActiveProjectClusters(
      {int limit = 12}) async {
    final rows = await _db.query(
      'project_clusters',
      where: "status = 'active'",
      orderBy: 'last_seen_at DESC',
      limit: limit,
    );
    return rows.map((row) {
      return ProjectCluster(
        projectId: row['project_id']! as String,
        label: _crypto.unprotect(row['label']),
        status: row['status']! as String,
        confidence: (row['confidence'] as num).toDouble(),
        messageCount: row['message_count']! as int,
        lastSeenMs: row['last_seen_at']! as int,
        participants: _stringListFromJson(row['participants_json']),
        citations: _mapListFromJson(row['citations_json']),
        updatedAtMs: row['updated_at']! as int,
      );
    }).toList(growable: false);
  }

  /// Recent messages exchanged with a sender. This filters after decrypting
  /// rows because sender addresses are intentionally not plaintext-indexed.
  Future<List<MessageEnvelope>> messagesForAddress(
    String email, {
    int limit = 50,
  }) async {
    final normalized = EmailHasher.normalize(email);
    if (normalized.isEmpty) return const [];
    final candidates = await listRecentMessages(
      limit: (limit * 12).clamp(limit, 600).toInt(),
    );
    return candidates
        .where((m) => EmailHasher.normalize(m.fromAddress) == normalized)
        .take(limit)
        .toList(growable: false);
  }

  /// Same as [listInboxByAccount] but filters by sent-at range in SQL
  /// so the classic view never silently drops the tail of a large date
  /// window. `fromMs` is inclusive, `toMs` is exclusive — the caller
  /// can pass `range.end + 1.day` to capture the full UI day.
  Future<List<MessageEnvelope>> listInboxByAccountInRange(
    String accountId, {
    required int fromMs,
    required int toMs,
    int limit = 200,
    int offset = 0,
  }) async {
    final rows = await _db.query(
      'messages',
      where:
          'account_id = ? AND is_outbound = 0 AND sent_at >= ? AND sent_at < ?',
      whereArgs: [accountId, fromMs, toMs],
      orderBy: 'sent_at DESC',
      limit: limit,
      offset: offset,
    );
    return rows.map(_messageFromRow).toList(growable: false);
  }

  Future<MessageEnvelope?> findById(String id) async {
    final rows = await _db.query(
      'messages',
      where: 'id = ?',
      whereArgs: [id],
      limit: 1,
    );
    if (rows.isEmpty) return null;
    return _messageFromRow(rows.first);
  }

  Future<List<MessageEnvelope>> findByIds(List<String> ids) async {
    if (ids.isEmpty) return const [];
    final placeholders = List.filled(ids.length, '?').join(',');
    final rows = await _db.query(
      'messages',
      where: 'id IN ($placeholders)',
      whereArgs: ids,
      orderBy: 'sent_at DESC',
    );
    return rows.map(_messageFromRow).toList(growable: false);
  }

  /// Latest cached message for each thread id. Used to turn gateway
  /// thread-level search hits back into tappable local envelopes.
  Future<List<MessageEnvelope>> latestByThreadIds(
      List<String> threadIds) async {
    if (threadIds.isEmpty) return const [];
    final unique = threadIds.toSet().toList(growable: false);
    final placeholders = List.filled(unique.length, '?').join(',');
    final rows = await _db.rawQuery('''
      SELECT *
      FROM (
        SELECT m.*,
               ROW_NUMBER() OVER (
                 PARTITION BY m.thread_id
                 ORDER BY m.sent_at DESC, m.server_seq DESC
               ) AS rn
        FROM messages m
        WHERE m.thread_id IN ($placeholders)
      )
      WHERE rn = 1
      ORDER BY sent_at DESC
    ''', unique);
    return rows.map(_messageFromRow).toList(growable: false);
  }

  Future<List<MessageEnvelope>> listThread(String threadId) async {
    final rows = await _db.query(
      'messages',
      where: 'thread_id = ?',
      whereArgs: [threadId],
      orderBy: 'sent_at ASC',
    );
    return rows.map(_messageFromRow).toList(growable: false);
  }

  /// Full-text search across subject + body_preview + from_address.
  /// Works fully offline — this is the "I'm offline but I can search my mails"
  /// guarantee.
  Future<List<MessageEnvelope>> search(
    String query, {
    String? accountId,
    int limit = 50,
  }) async {
    final tokens = _crypto.queryTokens(query);
    if (tokens.isNotEmpty) {
      final placeholders = List.filled(tokens.length, '?').join(',');
      final accountClause = accountId == null ? '' : 'AND m.account_id = ?';
      final args = <Object?>[...tokens];
      if (accountId != null) args.add(accountId);
      args
        ..add(tokens.length)
        ..add(limit);
      final rows = await _db.rawQuery('''
        SELECT m.*
        FROM messages m
        JOIN message_search_tokens t ON t.message_id = m.id
        WHERE t.token IN ($placeholders) $accountClause
        GROUP BY m.id
        HAVING COUNT(DISTINCT t.token) = ?
        ORDER BY m.sent_at DESC
        LIMIT ?
      ''', args);
      if (rows.isNotEmpty || tokens.length < 3) {
        return rows.map(_messageFromRow).toList(growable: false);
      }

      final relaxedArgs = <Object?>[...tokens];
      if (accountId != null) relaxedArgs.add(accountId);
      relaxedArgs
        ..add(tokens.length - 1)
        ..add(limit);
      final relaxedRows = await _db.rawQuery('''
        SELECT m.*, COUNT(DISTINCT t.token) AS token_matches
        FROM messages m
        JOIN message_search_tokens t ON t.message_id = m.id
        WHERE t.token IN ($placeholders) $accountClause
        GROUP BY m.id
        HAVING token_matches >= ?
        ORDER BY token_matches DESC, m.sent_at DESC
        LIMIT ?
      ''', relaxedArgs);
      return relaxedRows.map(_messageFromRow).toList(growable: false);
    }

    final q = _sanitizeFtsQuery(query);
    if (q.isEmpty) return const [];

    final accountClause = accountId == null ? '' : 'AND m.account_id = ?';
    final args = <Object?>[q];
    if (accountId != null) args.add(accountId);
    args.add(limit);

    try {
      final rows = await _db.rawQuery('''
        SELECT m.*
        FROM messages_fts f
        JOIN messages m ON m.rowid = f.rowid
        WHERE f.messages_fts MATCH ? $accountClause
        ORDER BY bm25(messages_fts), m.sent_at DESC
        LIMIT ?
      ''', args);
      return rows.map(_messageFromRow).toList(growable: false);
    } catch (_) {
      return const [];
    }
  }

  /// Practical client-side hybrid search filters layered over encrypted token
  /// lookup. Empty queries act like a filtered recent-mail view.
  Future<List<MessageEnvelope>> searchFiltered(
    String query, {
    String? accountId,
    int limit = 50,
    bool onlyUnread = false,
    bool onlyInbox = false,
    bool onlyWithAttachments = false,
    String? fromContains,
    int? newerThanMs,
  }) async {
    final q = query.trim();
    final candidateLimit = (limit * 5).clamp(limit, 300).toInt();
    final candidates = q.isEmpty
        ? await listRecentMessages(
            accountId: accountId,
            limit: candidateLimit,
            includeOutbound: false,
          )
        : await search(q, accountId: accountId, limit: candidateLimit);
    final fromNeedle = fromContains?.trim().toLowerCase();

    return candidates
        .where((m) {
          if (onlyUnread && !m.unread) return false;
          if (onlyInbox && m.folder != 'inbox') return false;
          if (onlyWithAttachments && !m.hasAttachments) return false;
          if (newerThanMs != null && m.sentAtMs < newerThanMs) return false;
          if (fromNeedle != null && fromNeedle.isNotEmpty) {
            final haystack = [
              m.fromAddress,
              m.fromDisplay ?? '',
              m.resolvedDisplayName ?? '',
              m.fromDomain,
            ].join(' ').toLowerCase();
            if (!haystack.contains(fromNeedle)) return false;
          }
          return true;
        })
        .take(limit)
        .toList(growable: false);
  }

  /// FTS5 is picky about unescaped syntax; we quote each term and join
  /// with implicit AND for forgiving user queries.
  static String _sanitizeFtsQuery(String raw) {
    final cleaned = raw.trim();
    if (cleaned.isEmpty) return '';
    return cleaned
        .split(RegExp(r'\s+'))
        .where((t) => t.isNotEmpty)
        .map((t) => '"${t.replaceAll('"', '""')}"')
        .join(' ');
  }

  // ── Attachments ────────────────────────────────────────────────────────

  Map<String, Object?> _protectedAttachmentRow(AttachmentMeta a) {
    final row = a.toRow();
    if (a.filename.isNotEmpty) row['filename'] = _crypto.protect(a.filename);
    return row;
  }

  AttachmentMeta _attachmentFromRow(Map<String, Object?> row) {
    final copy = Map<String, Object?>.from(row);
    copy['filename'] = _crypto.unprotect(copy['filename']);
    return AttachmentMeta.fromRow(copy);
  }

  Future<void> upsertAttachmentMeta(AttachmentMeta a) async {
    await _db.insert(
      'attachments',
      _protectedAttachmentRow(a),
      conflictAlgorithm: ConflictAlgorithm.replace,
    );
  }

  Future<AttachmentMeta?> findAttachment(String id) async {
    final rows = await _db.query(
      'attachments',
      where: 'id = ?',
      whereArgs: [id],
      limit: 1,
    );
    if (rows.isEmpty) return null;
    return _attachmentFromRow(rows.first);
  }

  Future<List<AttachmentMeta>> cachedAttachmentsByAccess() async {
    final rows = await _db.query(
      'attachments',
      where: 'cached_path IS NOT NULL',
      orderBy: 'last_accessed ASC',
    );
    return rows.map(_attachmentFromRow).toList(growable: false);
  }

  Future<void> markAttachmentCached({
    required String id,
    required String cachedPath,
    required int lastAccessedMs,
  }) async {
    await _db.update(
      'attachments',
      {
        'cached_path': cachedPath,
        'last_accessed': lastAccessedMs,
      },
      where: 'id = ?',
      whereArgs: [id],
    );
  }

  Future<void> markAttachmentEvicted(String id) async {
    await _db.update(
      'attachments',
      {'cached_path': null},
      where: 'id = ?',
      whereArgs: [id],
    );
  }

  Future<void> touchAttachmentAccess(
    String id,
    int nowMs,
  ) async {
    await _db.update(
      'attachments',
      {'last_accessed': nowMs},
      where: 'id = ?',
      whereArgs: [id],
    );
  }

  // ── Sync cursor ────────────────────────────────────────────────────────

  Future<int> lastServerSeq(String accountId) async {
    final rows = await _db.query(
      'sync_cursor',
      columns: ['last_server_seq'],
      where: 'account_id = ?',
      whereArgs: [accountId],
      limit: 1,
    );
    if (rows.isEmpty) return 0;
    return (rows.first['last_server_seq'] as int?) ?? 0;
  }

  Future<SyncCursorInfo?> syncCursor(String accountId) async {
    final rows = await _db.query(
      'sync_cursor',
      where: 'account_id = ?',
      whereArgs: [accountId],
      limit: 1,
    );
    if (rows.isEmpty) return null;
    return SyncCursorInfo.fromRow(rows.first);
  }

  Future<void> setSyncCursor({
    required String accountId,
    required int lastServerSeq,
    required int nowMs,
    int failureStreak = 0,
  }) async {
    await _db.insert(
      'sync_cursor',
      {
        'account_id': accountId,
        'last_server_seq': lastServerSeq,
        'last_pulled_at': nowMs,
        'failure_streak': failureStreak,
      },
      conflictAlgorithm: ConflictAlgorithm.replace,
    );
  }

  Future<void> bumpSyncFailure(String accountId) async {
    await _db.rawUpdate(
      'UPDATE sync_cursor SET failure_streak = failure_streak + 1 WHERE account_id = ?',
      [accountId],
    );
  }

  // ── Outbound queue ─────────────────────────────────────────────────────

  Future<void> enqueueOutbound({
    required String accountId,
    required String op,
    required String payloadJson,
    required String idempotencyKey,
    required int nowMs,
  }) async {
    // Idempotency: if an op with this key already exists, we leave it alone
    // and let the sync worker drain it normally.
    await _db.insert(
      'outbound_queue',
      {
        'account_id': accountId,
        'op': op,
        'payload': _crypto.protect(payloadJson),
        'idempotency_key': idempotencyKey,
        'created_at': nowMs,
      },
      conflictAlgorithm: ConflictAlgorithm.ignore,
    );
  }

  OutboundOp _outboundFromRow(Map<String, Object?> row) {
    final copy = Map<String, Object?>.from(row);
    copy['payload'] = _crypto.unprotect(copy['payload']);
    return OutboundOp.fromRow(copy);
  }

  FailedOutboundOp _failedOutboundFromRow(Map<String, Object?> row) {
    final copy = Map<String, Object?>.from(row);
    copy['payload'] = _crypto.unprotect(copy['payload']);
    copy['error'] = _crypto.unprotect(copy['error']);
    return FailedOutboundOp.fromRow(copy);
  }

  Future<List<OutboundOp>> pendingOutbound({int limit = 100}) async {
    final rows = await _db.query(
      'outbound_queue',
      orderBy: 'created_at ASC',
      limit: limit,
    );
    return rows.map(_outboundFromRow).toList(growable: false);
  }

  Future<List<FailedOutboundOp>> failedOutbound({int limit = 100}) async {
    final rows = await _db.query(
      'outbound_failures',
      orderBy: 'failed_at DESC',
      limit: limit,
    );
    return rows.map(_failedOutboundFromRow).toList(growable: false);
  }

  Future<void> markOutboundSuccess(int id) async {
    await _db.delete('outbound_queue', where: 'id = ?', whereArgs: [id]);
  }

  Future<void> markOutboundFailure({
    required int id,
    required String error,
  }) async {
    await _db.rawUpdate(
      'UPDATE outbound_queue SET attempts = attempts + 1, last_error = ? WHERE id = ?',
      [error, id],
    );
  }

  Future<void> markOutboundPermanentFailure({
    required int id,
    required String error,
    required int failedAtMs,
  }) async {
    final rows = await _db.query(
      'outbound_queue',
      where: 'id = ?',
      whereArgs: [id],
      limit: 1,
    );
    if (rows.isEmpty) return;
    final row = rows.first;
    await _db.transaction((txn) async {
      await txn.insert(
        'outbound_failures',
        {
          'account_id': row['account_id'],
          'op': row['op'],
          'payload': _crypto.protect(_crypto.unprotect(row['payload'])),
          'idempotency_key': row['idempotency_key'],
          'attempts': ((row['attempts'] as int?) ?? 0) + 1,
          'error': _crypto.protect(error),
          'created_at': row['created_at'],
          'failed_at': failedAtMs,
        },
        conflictAlgorithm: ConflictAlgorithm.replace,
      );
      await txn.delete('outbound_queue', where: 'id = ?', whereArgs: [id]);
    });
  }

  // ── Mailbox mutations (mark-read / archive) ────────────────────────────
  //
  // All mutations follow the same shape: optimistic local write, plus
  // an outbound-queue row that the sync worker drains against the
  // gateway's `/v1/mail/apply` endpoint. Idempotency keys are stable
  // for the (op, message_id) pair so retries collapse cleanly.

  /// Flip the unread flag locally and queue a server-side `mark_read`
  /// op. The gateway accepts a single `mark_read` op with a `read`
  /// boolean — `read: false` is the "mark unread" path. Idempotency
  /// keys are stable for the (op, message_id, intent) triple so retries
  /// collapse cleanly.
  Future<void> markRead({
    required String messageId,
    required bool read,
    required int nowMs,
  }) async {
    final env = await findById(messageId);
    if (env == null) return;
    await _db.transaction((txn) async {
      await txn.update(
        'messages',
        {'unread': read ? 0 : 1},
        where: 'id = ?',
        whereArgs: [messageId],
      );
      final rows = await txn.query(
        'messages',
        where: 'id = ?',
        whereArgs: [messageId],
        limit: 1,
      );
      if (rows.isNotEmpty) {
        await _upsertMailIntelligence(txn, _messageFromRow(rows.first), nowMs);
      }
    });
    final id = _jsonEscape(messageId);
    final payload = '{"message_id":"$id","read":$read}';
    await enqueueOutbound(
      accountId: env.accountId,
      op: 'mark_read',
      payloadJson: payload,
      idempotencyKey: 'mark_${read ? 'read' : 'unread'}_$messageId',
      nowMs: nowMs,
    );
  }

  /// Move the underlying *thread* out of the inbox locally and queue
  /// the gateway-side `archive` op. The gateway requires a thread_id
  /// because Gmail's `/threads/:id/modify` is the cheaper API; we look
  /// it up from the envelope row.
  Future<void> archive({
    required String messageId,
    required int nowMs,
  }) async {
    final env = await findById(messageId);
    if (env == null) return;
    await _db.transaction((txn) async {
      await txn.update(
        'messages',
        {'folder': 'archive'},
        where: 'thread_id = ?',
        whereArgs: [env.threadId],
      );
      final rows = await txn.query(
        'messages',
        where: 'thread_id = ?',
        whereArgs: [env.threadId],
      );
      for (final row in rows) {
        await _upsertMailIntelligence(txn, _messageFromRow(row), nowMs);
      }
    });
    final tid = _jsonEscape(env.threadId);
    final payload = '{"thread_id":"$tid"}';
    await enqueueOutbound(
      accountId: env.accountId,
      op: 'archive',
      payloadJson: payload,
      idempotencyKey: 'archive_${env.threadId}',
      nowMs: nowMs,
    );
  }

  /// Reverse a recent archive while the server-side op is still
  /// queued. Returns true when the queued op was found and removed.
  /// Caller passes the same message id used for [archive]; we look up
  /// the thread to restore every envelope back to the inbox.
  Future<bool> undoArchive({
    required String messageId,
  }) async {
    final env = await findById(messageId);
    if (env == null) return false;
    final removed = await _db.delete(
      'outbound_queue',
      where: 'op = ? AND idempotency_key = ?',
      whereArgs: ['archive', 'archive_${env.threadId}'],
    );
    if (removed == 0) return false;
    await _db.transaction((txn) async {
      await txn.update(
        'messages',
        {'folder': 'inbox'},
        where: 'thread_id = ?',
        whereArgs: [env.threadId],
      );
      final rows = await txn.query(
        'messages',
        where: 'thread_id = ?',
        whereArgs: [env.threadId],
      );
      final nowMs = DateTime.now().millisecondsSinceEpoch;
      for (final row in rows) {
        await _upsertMailIntelligence(txn, _messageFromRow(row), nowMs);
      }
    });
    return true;
  }

  // â”€â”€ Constrained mail tasks â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€â”€

  Map<String, Object?> _protectedTaskRow(MailTask task) {
    return {
      'id': task.id,
      'account_id': task.accountId,
      'message_id': task.messageId,
      'thread_id': task.threadId,
      'task_type': task.taskType,
      'title': _crypto.protect(task.title),
      'note': _crypto.protect(task.note),
      'source_subject': _crypto.protect(task.sourceSubject),
      'source_from': _crypto.protect(task.sourceFrom),
      'due_at': task.dueAtMs,
      'status': task.status,
      'created_at': task.createdAtMs,
      'updated_at': task.updatedAtMs,
    };
  }

  MailTask _taskFromRow(Map<String, Object?> row) {
    final copy = Map<String, Object?>.from(row);
    for (final key in const [
      'title',
      'note',
      'source_subject',
      'source_from'
    ]) {
      copy[key] = _crypto.unprotect(copy[key]);
    }
    return MailTask.fromRow(copy);
  }

  Future<MailTask?> createMailTask({
    required String messageId,
    required String taskType,
    required String title,
    required String note,
    required int dueAtMs,
    required int nowMs,
  }) async {
    if (taskType != 'reminder' && taskType != 'follow_up') {
      throw ArgumentError.value(taskType, 'taskType', 'Unsupported mail task');
    }
    final env = await findById(messageId);
    if (env == null) return null;
    final taskId = 'task_${messageId}_$nowMs';
    final cleanTitle =
        title.trim().isEmpty ? _defaultTaskTitle(taskType, env) : title.trim();
    final cleanNote = note.trim();
    final task = MailTask(
      id: taskId,
      accountId: env.accountId,
      messageId: env.id,
      threadId: env.threadId,
      taskType: taskType,
      title: cleanTitle,
      note: cleanNote,
      sourceSubject: env.subject,
      sourceFrom: env.fromAddress,
      dueAtMs: dueAtMs,
      status: 'open',
      createdAtMs: nowMs,
      updatedAtMs: nowMs,
    );
    await _db.insert(
      'mail_tasks',
      _protectedTaskRow(task),
      conflictAlgorithm: ConflictAlgorithm.replace,
    );

    await enqueueOutbound(
      accountId: env.accountId,
      op: 'convert_to_task',
      payloadJson: jsonEncode({
        'task_id': taskId,
        'message_id': env.id,
        'thread_id': env.threadId,
        'task_type': taskType,
        'title': cleanTitle,
        'note': cleanNote,
        'due_at_unix': dueAtMs ~/ 1000,
      }),
      idempotencyKey: 'task_$taskId',
      nowMs: nowMs,
    );

    final rows = await _db.query(
      'mail_tasks',
      where: 'id = ?',
      whereArgs: [taskId],
      limit: 1,
    );
    return rows.isEmpty ? null : _taskFromRow(rows.first);
  }

  Future<List<MailTask>> openMailTasks({int limit = 100}) async {
    final rows = await _db.query(
      'mail_tasks',
      where: "status = 'open'",
      orderBy: 'due_at ASC, created_at ASC',
      limit: limit,
    );
    return rows.map(_taskFromRow).toList(growable: false);
  }

  Future<MailTask?> snoozeMessage({
    required String messageId,
    required int dueAtMs,
    required String note,
    required int nowMs,
  }) async {
    final env = await findById(messageId);
    if (env == null) return null;
    final taskId = 'snooze_${messageId}_$dueAtMs';
    final title =
        env.subject.isEmpty ? 'Snoozed email' : 'Snoozed: ${env.subject}';
    final task = MailTask(
      id: taskId,
      accountId: env.accountId,
      messageId: env.id,
      threadId: env.threadId,
      taskType: 'reminder',
      title: title,
      note: note.trim(),
      sourceSubject: env.subject,
      sourceFrom: env.fromAddress,
      dueAtMs: dueAtMs,
      status: 'open',
      createdAtMs: nowMs,
      updatedAtMs: nowMs,
    );
    await _db.transaction((txn) async {
      await txn.update(
        'messages',
        {'folder': 'archive'},
        where: 'thread_id = ?',
        whereArgs: [env.threadId],
      );
      await txn.insert(
        'mail_tasks',
        _protectedTaskRow(task),
        conflictAlgorithm: ConflictAlgorithm.replace,
      );
    });
    await enqueueOutbound(
      accountId: env.accountId,
      op: 'snooze',
      payloadJson: jsonEncode({
        'task_id': taskId,
        'message_id': env.id,
        'thread_id': env.threadId,
        'subject': env.subject,
        'title': title,
        'note': note.trim(),
        'due_at_unix': dueAtMs ~/ 1000,
      }),
      idempotencyKey: 'snooze_${env.threadId}_$dueAtMs',
      nowMs: nowMs,
    );

    final rows = await _db.query(
      'mail_tasks',
      where: 'id = ?',
      whereArgs: [taskId],
      limit: 1,
    );
    return rows.isEmpty ? null : _taskFromRow(rows.first);
  }

  static String _defaultTaskTitle(String taskType, MessageEnvelope env) {
    if (taskType == 'follow_up') {
      return 'Follow up with ${env.effectiveDisplayName}';
    }
    return env.subject.isEmpty
        ? 'Reminder from email'
        : 'Reminder: ${env.subject}';
  }

  static String _jsonEscape(String s) =>
      s.replaceAll(r'\', r'\\').replaceAll('"', r'\"');

  Future<void> close() => _db.close();

  // ── Contact Profiles & Email Resolution ────────────────────────────────

  /// Insert or update a contact profile.
  Future<void> upsertContactProfile(ContactProfile profile) async {
    await _db.insert(
      'contact_profiles',
      _protectedContactRow(profile),
      conflictAlgorithm: ConflictAlgorithm.replace,
    );
  }

  Map<String, Object?> _protectedContactRow(ContactProfile profile) {
    final row = profile.toJson();
    for (final key in const [
      'display_name',
      'user_alias',
      'emails',
      'phone_numbers',
    ]) {
      final value = row[key] as String?;
      if (value != null && value.isNotEmpty) {
        row[key] = _crypto.protect(value);
      }
    }
    return row;
  }

  ContactProfile _contactFromRow(Map<String, Object?> row) {
    final copy = Map<String, dynamic>.from(row);
    for (final key in const [
      'display_name',
      'user_alias',
      'emails',
      'phone_numbers',
    ]) {
      if (copy[key] != null) copy[key] = _crypto.unprotect(copy[key]);
    }
    return ContactProfile.fromJson(copy);
  }

  /// Get a contact profile by person_id.
  Future<ContactProfile?> getContactProfile(String personId) async {
    final rows = await _db.query(
      'contact_profiles',
      where: 'person_id = ?',
      whereArgs: [personId],
      limit: 1,
    );
    if (rows.isEmpty) return null;
    return _contactFromRow(rows.first);
  }

  /// Create or update email->person mapping.
  Future<void> upsertEmailMapping(EmailPersonMapping mapping) async {
    await _db.insert(
      'email_person_mappings',
      mapping.toJson(),
      conflictAlgorithm: ConflictAlgorithm.replace,
    );
  }

  /// Look up person_id by email hash.
  Future<String?> lookupPersonByEmail(String email) async {
    final hash = EmailHasher.hash(email);
    final rows = await _db.query(
      'email_person_mappings',
      where: 'email_hash = ?',
      whereArgs: [hash],
      limit: 1,
    );
    if (rows.isEmpty) return null;
    return rows.first['person_id'] as String?;
  }

  /// Get all contact profiles (for alias management UI).
  Future<List<ContactProfile>> getAllContactProfiles() async {
    final rows = await _db.query(
      'contact_profiles',
      orderBy: 'updated_at DESC',
    );
    return rows.map(_contactFromRow).toList();
  }

  /// Update user alias for a person.
  Future<void> setUserAlias(String personId, String? alias) async {
    await _db.update(
      'contact_profiles',
      {
        'user_alias': alias == null ? null : _crypto.protect(alias),
        'updated_at': DateTime.now().millisecondsSinceEpoch,
      },
      where: 'person_id = ?',
      whereArgs: [personId],
    );
  }

  /// Delete a contact profile and all its email mappings (cascades).
  Future<void> deleteContactProfile(String personId) async {
    await _db.delete(
      'contact_profiles',
      where: 'person_id = ?',
      whereArgs: [personId],
    );
  }

  // ── Relationship facts ────────────────────────────────────────────────

  static String relationshipPersonKeyForEmail(String email) {
    final normalized = EmailHasher.normalize(email);
    return normalized.isEmpty ? '' : EmailHasher.hash(normalized);
  }

  Map<String, Object?> _protectedRelationshipFactRow(
    RelationshipFact fact,
  ) {
    final row = fact.toRow();
    row['label'] = _crypto.protect(fact.label);
    row['value'] = _crypto.protect(fact.value);
    row['source'] = _crypto.protect(fact.source);
    return row;
  }

  RelationshipFact _relationshipFactFromRow(Map<String, Object?> row) {
    final copy = Map<String, Object?>.from(row);
    copy['label'] = _crypto.unprotect(copy['label']);
    copy['value'] = _crypto.unprotect(copy['value']);
    copy['source'] = _crypto.unprotect(copy['source']);
    return RelationshipFact.fromRow(copy);
  }

  Future<List<RelationshipFact>> relationshipFactsForEmail(
    String email, {
    int limit = 30,
  }) async {
    final key = relationshipPersonKeyForEmail(email);
    if (key.isEmpty) return const [];
    final rows = await _db.query(
      'relationship_facts',
      where: 'person_key = ? AND deleted_at IS NULL',
      whereArgs: [key],
      orderBy: 'updated_at DESC',
      limit: limit,
    );
    return rows.map(_relationshipFactFromRow).toList(growable: false);
  }

  Future<RelationshipFact> saveRelationshipFactForEmail({
    required String email,
    required String label,
    required String value,
    String source = 'user',
    String? sourceMessageId,
    String? sourceThreadId,
    double confidence = 1.0,
    int? nowMs,
  }) async {
    final key = relationshipPersonKeyForEmail(email);
    if (key.isEmpty) {
      throw ArgumentError.value(
          email, 'email', 'Cannot save fact for empty email');
    }
    final now = nowMs ?? DateTime.now().millisecondsSinceEpoch;
    final cleanLabel = label.trim().isEmpty ? 'note' : label.trim();
    final cleanValue = value.trim();
    if (cleanValue.isEmpty) {
      throw ArgumentError.value(value, 'value', 'Cannot save an empty fact');
    }
    final fact = RelationshipFact(
      id: 'fact_${now}_${cleanLabel.toLowerCase().hashCode.abs()}',
      personKey: key,
      label: cleanLabel,
      value: cleanValue,
      source: source.trim().isEmpty ? 'user' : source.trim(),
      sourceMessageId: sourceMessageId,
      sourceThreadId: sourceThreadId,
      confidence: confidence.clamp(0.0, 1.0).toDouble(),
      createdAtMs: now,
      updatedAtMs: now,
    );
    await _db.insert(
      'relationship_facts',
      _protectedRelationshipFactRow(fact),
      conflictAlgorithm: ConflictAlgorithm.replace,
    );
    return fact;
  }

  Future<void> deleteRelationshipFact(String id) async {
    await _db.update(
      'relationship_facts',
      {'deleted_at': DateTime.now().millisecondsSinceEpoch},
      where: 'id = ?',
      whereArgs: [id],
    );
  }

  /// Update message with resolved person info.
  Future<void> updateMessagePersonResolution({
    required String messageId,
    required String? personId,
    required String? resolvedDisplayName,
  }) async {
    await _db.update(
      'messages',
      {
        'person_id': personId,
        'resolved_display_name': resolvedDisplayName == null
            ? null
            : _crypto.protect(resolvedDisplayName),
      },
      where: 'id = ?',
      whereArgs: [messageId],
    );
    final env = await findById(messageId);
    if (env != null) {
      await _replaceSearchTokens(_db, env);
    }
  }
}
