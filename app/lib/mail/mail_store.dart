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
import 'dart:io';

import 'package:flutter/foundation.dart' show immutable;
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';
import 'package:sqflite_common_ffi/sqflite_ffi.dart';

import '../contacts/contact_profile.dart';

const int _kSchemaVersion = 3;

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

  OutboundOp({
    required this.id,
    required this.accountId,
    required this.op,
    required this.payloadJson,
    required this.idempotencyKey,
    required this.attempts,
    required this.createdAtMs,
  });

  static OutboundOp fromRow(Map<String, Object?> r) => OutboundOp(
        id: r['id']! as int,
        accountId: r['account_id']! as String,
        op: r['op']! as String,
        payloadJson: (r['payload'] as String?) ?? '{}',
        idempotencyKey: r['idempotency_key']! as String,
        attempts: (r['attempts'] as int?) ?? 0,
        createdAtMs: (r['created_at'] as int?) ?? 0,
      );
}

/// Offline-first mail store.
class MailStore {
  MailStore._(this._db);

  final Database _db;

  /// Open or create the single process-wide mail database.
  /// On desktop/test builds, sqflite_common_ffi backs sqflite's API.
  static Future<MailStore> open({String? overridePath}) async {
    if (_needsFfiInit()) {
      sqfliteFfiInit();
      databaseFactory = databaseFactoryFfi;
    }
    final dir = overridePath ??
        p.join((await getApplicationSupportDirectory()).path, 'mezaam');
    await Directory(dir).create(recursive: true);
    final path = p.join(dir, 'mail.db');
    final db = await openDatabase(
      path,
      version: _kSchemaVersion,
      onConfigure: _onConfigure,
      onCreate: _onCreate,
      onUpgrade: _onUpgrade,
    );
    return MailStore._(db);
  }

  static bool _needsFfiInit() {
    // Flutter mobile ships sqflite natively. For desktop + unit tests, we
    // route through the FFI backend.
    if (Platform.isAndroid || Platform.isIOS) return false;
    return true;
  }

  static Future<void> _onConfigure(Database db) async {
    await db.execute('PRAGMA foreign_keys = ON');
    await db.execute('PRAGMA journal_mode = WAL');
    await db.execute('PRAGMA synchronous = NORMAL');
  }

  static Future<void> _onCreate(Database db, int version) async {
    await _createV1(db);
    await _createV2(db);
    await _createV3(db);
  }

  static Future<void> _onUpgrade(Database db, int from, int to) async {
    // Forward-migration scaffold: each version bump appends its own block.
    if (from < 2) {
      await _createV2(db);
    }
    if (from < 3) {
      await _createV3(db);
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

    // FTS5 virtual table indexed on subject + body_preview + from_address.
    // External content so we don't duplicate bulk text — triggers keep the
    // index aligned with the base table.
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

  // ── Accounts ───────────────────────────────────────────────────────────

  Future<void> upsertAccount(MailAccount a) async {
    await _db.insert(
      'accounts',
      a.toRow(),
      conflictAlgorithm: ConflictAlgorithm.replace,
    );
  }

  Future<List<MailAccount>> listAccounts() async {
    final rows = await _db.query('accounts', orderBy: 'email ASC');
    return rows.map(MailAccount.fromRow).toList(growable: false);
  }

  // ── Messages ───────────────────────────────────────────────────────────

  Future<void> upsertMessage(MessageEnvelope m) async {
    await _db.insert(
      'messages',
      m.toRow(),
      conflictAlgorithm: ConflictAlgorithm.replace,
    );
  }

  /// Bulk upsert inside a single transaction — used by the sync engine to
  /// apply a delta batch. Atomic: either all rows land or none do.
  Future<void> upsertMessages(List<MessageEnvelope> batch) async {
    if (batch.isEmpty) return;
    await _db.transaction((txn) async {
      for (final m in batch) {
        await txn.insert(
          'messages',
          m.toRow(),
          conflictAlgorithm: ConflictAlgorithm.replace,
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
        await txn.insert(
          'messages',
          m.toRow(),
          conflictAlgorithm: ConflictAlgorithm.replace,
        );
      }
      // 2. Upsert all attachments
      for (final a in attachments) {
        await txn.insert(
          'attachments',
          a.toRow(),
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
    return rows.map(MessageEnvelope.fromRow).toList(growable: false);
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
    return rows.map(MessageEnvelope.fromRow).toList(growable: false);
  }

  Future<MessageEnvelope?> findById(String id) async {
    final rows = await _db.query(
      'messages',
      where: 'id = ?',
      whereArgs: [id],
      limit: 1,
    );
    if (rows.isEmpty) return null;
    return MessageEnvelope.fromRow(rows.first);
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
    return rows.map(MessageEnvelope.fromRow).toList(growable: false);
  }

  Future<List<MessageEnvelope>> listThread(String threadId) async {
    final rows = await _db.query(
      'messages',
      where: 'thread_id = ?',
      whereArgs: [threadId],
      orderBy: 'sent_at ASC',
    );
    return rows.map(MessageEnvelope.fromRow).toList(growable: false);
  }

  /// Full-text search across subject + body_preview + from_address.
  /// Works fully offline — this is the "I'm offline but I can search my mails"
  /// guarantee.
  Future<List<MessageEnvelope>> search(
    String query, {
    String? accountId,
    int limit = 50,
  }) async {
    final q = _sanitizeFtsQuery(query);
    if (q.isEmpty) return const [];

    final accountClause = accountId == null ? '' : 'AND m.account_id = ?';
    final args = <Object?>[q];
    if (accountId != null) args.add(accountId);
    args.add(limit);

    final rows = await _db.rawQuery('''
      SELECT m.*
      FROM messages_fts f
      JOIN messages m ON m.rowid = f.rowid
      WHERE f.messages_fts MATCH ? $accountClause
      ORDER BY bm25(messages_fts), m.sent_at DESC
      LIMIT ?
    ''', args);
    return rows.map(MessageEnvelope.fromRow).toList(growable: false);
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

  Future<void> upsertAttachmentMeta(AttachmentMeta a) async {
    await _db.insert(
      'attachments',
      a.toRow(),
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
    return AttachmentMeta.fromRow(rows.first);
  }

  Future<List<AttachmentMeta>> cachedAttachmentsByAccess() async {
    final rows = await _db.query(
      'attachments',
      where: 'cached_path IS NOT NULL',
      orderBy: 'last_accessed ASC',
    );
    return rows.map(AttachmentMeta.fromRow).toList(growable: false);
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
        'payload': payloadJson,
        'idempotency_key': idempotencyKey,
        'created_at': nowMs,
      },
      conflictAlgorithm: ConflictAlgorithm.ignore,
    );
  }

  Future<List<OutboundOp>> pendingOutbound({int limit = 100}) async {
    final rows = await _db.query(
      'outbound_queue',
      orderBy: 'created_at ASC',
      limit: limit,
    );
    return rows.map(OutboundOp.fromRow).toList(growable: false);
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
    await _db.update(
      'messages',
      {'unread': read ? 0 : 1},
      where: 'id = ?',
      whereArgs: [messageId],
    );
    final id = _jsonEscape(messageId);
    final payload = '{"message_id":"$id","read":$read}';
    await enqueueOutbound(
      accountId: env.accountId,
      op: 'mark_read',
      payloadJson: payload,
      idempotencyKey: 'mark_${read ? 'read' : 'unread'}_${messageId}_$nowMs',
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
    await _db.update(
      'messages',
      {'folder': 'archive'},
      where: 'thread_id = ?',
      whereArgs: [env.threadId],
    );
    final tid = _jsonEscape(env.threadId);
    final payload = '{"thread_id":"$tid"}';
    await enqueueOutbound(
      accountId: env.accountId,
      op: 'archive',
      payloadJson: payload,
      idempotencyKey: 'archive_${env.threadId}_$nowMs',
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
      where: 'op = ? AND idempotency_key LIKE ?',
      whereArgs: ['archive', 'archive_${env.threadId}_%'],
    );
    if (removed == 0) return false;
    await _db.update(
      'messages',
      {'folder': 'inbox'},
      where: 'thread_id = ?',
      whereArgs: [env.threadId],
    );
    return true;
  }

  static String _jsonEscape(String s) =>
      s.replaceAll(r'\', r'\\').replaceAll('"', r'\"');

  Future<void> close() => _db.close();

  // ── Contact Profiles & Email Resolution ────────────────────────────────

  /// Insert or update a contact profile.
  Future<void> upsertContactProfile(ContactProfile profile) async {
    await _db.insert(
      'contact_profiles',
      profile.toJson(),
      conflictAlgorithm: ConflictAlgorithm.replace,
    );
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
    return ContactProfile.fromJson(rows.first);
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
    return rows.map(ContactProfile.fromJson).toList();
  }

  /// Update user alias for a person.
  Future<void> setUserAlias(String personId, String? alias) async {
    await _db.update(
      'contact_profiles',
      {
        'user_alias': alias,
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
        'resolved_display_name': resolvedDisplayName,
      },
      where: 'id = ?',
      whereArgs: [messageId],
    );
  }
}
