// 20 MB LRU attachment cache.
//
// Attachments live as raw byte files on disk under the app's support
// directory. The authoritative "is cached?" signal is the
// `attachments.cached_path` column on [MailStore]; this class keeps the
// filesystem and that metadata coherent, and evicts the least-recently
// accessed files when the combined cache size exceeds [maxBytes].
//
// Reads flow through [readBytes], which touches `last_accessed` so the
// LRU order tracks real usage (not just download time). Writes flow
// through [store], which streams the bytes to disk first, then runs the
// eviction sweep so we never deny a just-downloaded file because it
// pushed us over budget.

import 'dart:async';
import 'dart:io';
import 'dart:typed_data';

import 'package:crypto/crypto.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';

import 'mail_store.dart';

/// 20 MiB budget — the product cap for offline attachment reach.
const int kDefaultAttachmentCacheMaxBytes = 20 * 1024 * 1024;

class AttachmentCache {
  AttachmentCache._(this._store, this._rootDir, this.maxBytes);

  final MailStore _store;
  final Directory _rootDir;
  final int maxBytes;

  /// Create the cache rooted under `<appSupport>/mezaam/attachments`.
  static Future<AttachmentCache> open(
    MailStore store, {
    int maxBytes = kDefaultAttachmentCacheMaxBytes,
    String? overrideRoot,
  }) async {
    final base = overrideRoot ??
        p.join(
          (await getApplicationSupportDirectory()).path,
          'mezaam',
          'attachments',
        );
    final dir = Directory(base);
    if (!await dir.exists()) {
      await dir.create(recursive: true);
    }
    return AttachmentCache._(store, dir, maxBytes);
  }

  Directory get rootDir => _rootDir;

  /// Total bytes currently held on disk. Derived from the metadata table
  /// so we don't pay an `ls` every call.
  Future<int> currentBytes() async {
    final cached = await _store.cachedAttachmentsByAccess();
    var total = 0;
    for (final a in cached) {
      total += a.sizeBytes;
    }
    return total;
  }

  /// Write [bytes] for the given attachment, verifying the SHA-256
  /// matches the stored meta. On mismatch, nothing is written and the
  /// caller sees a [StateError] — silent corruption is worse than a
  /// re-download.
  Future<File> store(AttachmentMeta meta, Uint8List bytes) async {
    final digest = sha256.convert(bytes).toString();
    if (meta.sha256.isNotEmpty && digest != meta.sha256) {
      throw StateError(
        'attachment sha256 mismatch for ${meta.id}: '
        'expected ${meta.sha256}, got $digest',
      );
    }

    final file = File(_pathFor(meta));
    await file.parent.create(recursive: true);
    await file.writeAsBytes(bytes, flush: true);

    final now = DateTime.now().millisecondsSinceEpoch;
    await _store.markAttachmentCached(
      id: meta.id,
      cachedPath: file.path,
      lastAccessedMs: now,
    );

    // Eviction runs *after* the write so a single attachment larger than
    // the budget still lands (and then immediately gets sweep-evicted if
    // truly over cap). The common case — attachments well under 20 MB —
    // simply trims older entries.
    await _evictToBudget();
    return file;
  }

  /// Read the cached bytes, or null if the attachment isn't cached or
  /// the on-disk file has vanished. Touches `last_accessed` so the LRU
  /// ordering tracks actual reads.
  Future<Uint8List?> readBytes(String attachmentId) async {
    final meta = await _store.findAttachment(attachmentId);
    if (meta == null || meta.cachedPath == null) return null;

    final f = File(meta.cachedPath!);
    if (!await f.exists()) {
      // Metadata says cached but disk disagrees — heal it.
      await _store.markAttachmentEvicted(meta.id);
      return null;
    }

    final now = DateTime.now().millisecondsSinceEpoch;
    await _store.touchAttachmentAccess(meta.id, now);
    return f.readAsBytes();
  }

  /// Explicit eviction hook — callable on account logout, settings
  /// "clear cache", or test teardown.
  Future<void> evictAll() async {
    final cached = await _store.cachedAttachmentsByAccess();
    for (final a in cached) {
      await _removeFile(a);
      await _store.markAttachmentEvicted(a.id);
    }
  }

  /// Drop items until total bytes ≤ [maxBytes]. Oldest-access first.
  Future<void> _evictToBudget() async {
    // cachedAttachmentsByAccess returns ASC last_accessed → oldest first.
    final cached = await _store.cachedAttachmentsByAccess();
    var total = 0;
    for (final a in cached) {
      total += a.sizeBytes;
    }
    if (total <= maxBytes) return;

    for (final a in cached) {
      if (total <= maxBytes) break;
      await _removeFile(a);
      await _store.markAttachmentEvicted(a.id);
      total -= a.sizeBytes;
    }
  }

  Future<void> _removeFile(AttachmentMeta a) async {
    final cachedPath = a.cachedPath;
    if (cachedPath == null) return;
    final f = File(cachedPath);
    if (await f.exists()) {
      await f.delete();
    }
  }

  /// Filename derived from sha256 so collisions are impossible and
  /// redownloads are idempotent on disk.
  String _pathFor(AttachmentMeta meta) {
    final digest = meta.sha256.isNotEmpty ? meta.sha256 : meta.id;
    final prefix = digest.length >= 2 ? digest.substring(0, 2) : '__';
    return p.join(_rootDir.path, prefix, digest);
  }
}
