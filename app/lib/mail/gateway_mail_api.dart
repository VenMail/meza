import '../api/gateway_client.dart';
import 'mail_store.dart';
import 'sync_engine.dart';

/// Concrete [MailApi] backed by the Rust gateway.
///
/// This is the missing bridge between the local offline queue and the
/// provider-backed `/v1/mail/delta` + `/v1/mail/apply` endpoints.
class GatewayMailApi implements MailApi {
  const GatewayMailApi(this._client, this._userId);

  final GatewayClient _client;
  final String _userId;

  @override
  Future<DeltaBatch> fetchDelta({
    required String accountId,
    required int since,
    int limit = 200,
  }) async {
    final json = await _client.postJson('/v1/mail/delta', <String, dynamic>{
      'user_id': _userId,
      'account_id': accountId,
      'since': since,
      'limit': limit,
    });

    final envelopes = ((json['envelopes'] as List?) ?? const <Object?>[])
        .whereType<Map<Object?, Object?>>()
        .map((m) => _envelopeFromJson(m.cast<String, dynamic>()))
        .toList(growable: false);
    final attachments = ((json['attachments'] as List?) ?? const <Object?>[])
        .whereType<Map<Object?, Object?>>()
        .map((m) => _attachmentFromJson(m.cast<String, dynamic>()))
        .toList(growable: false);

    return DeltaBatch(
      envelopes: envelopes,
      attachments: attachments,
      highWatermark: _asInt(json['high_watermark']),
    );
  }

  @override
  Future<ApplyResult> applyOutbound({
    required String accountId,
    required String op,
    required String payloadJson,
    required String idempotencyKey,
  }) async {
    try {
      final json = await _client.postJson('/v1/mail/apply', <String, dynamic>{
        'user_id': _userId,
        'account_id': accountId,
        'op': op,
        'payload_json': payloadJson,
        'idempotency_key': idempotencyKey,
      });
      return switch (json['status'] as String?) {
        'success' => ApplyResult.success,
        'permanent_failure' => ApplyResult.permanentFailure,
        _ => ApplyResult.transientFailure,
      };
    } on GatewayException catch (e) {
      return e.isClientError
          ? ApplyResult.permanentFailure
          : ApplyResult.transientFailure;
    } catch (_) {
      return ApplyResult.transientFailure;
    }
  }

  static MessageEnvelope _envelopeFromJson(Map<String, dynamic> json) {
    final from = (json['from_address'] as String?) ?? '';
    final domain = (json['from_domain'] as String?) ??
        (from.contains('@') ? from.split('@').last.toLowerCase() : '');
    return MessageEnvelope(
      id: (json['id'] as String?) ?? '',
      accountId: (json['account_id'] as String?) ?? '',
      threadId: (json['thread_id'] as String?) ?? '',
      messageUid: (json['message_uid'] as String?) ?? '',
      subject: (json['subject'] as String?) ?? '',
      bodyPreview: (json['body_preview'] as String?) ?? '',
      fromAddress: from,
      fromDomain: domain,
      fromDisplay: json['from_display'] as String?,
      isOutbound: _asBool(json['is_outbound']),
      unread: _asBool(json['unread'], defaultValue: true),
      hasAttachments: _asBool(json['has_attachments']),
      folder: (json['folder'] as String?) ?? 'inbox',
      sentAtMs: _asInt(json['sent_at_ms']),
      serverSeq: _asInt(json['server_seq']),
      originCountry: json['origin_country'] as String?,
      originCity: json['origin_city'] as String?,
      authDkim: _asInt(json['auth_dkim']),
      authSpf: _asInt(json['auth_spf']),
      authDmarc: _asInt(json['auth_dmarc']),
      isBulk: _asBool(json['is_bulk']),
      listId: json['list_id'] as String?,
      unsubscribeUrl: json['unsubscribe_url'] as String?,
      inReplyTo: json['in_reply_to'] as String?,
      referencesChain: json['references_chain'] as String?,
    );
  }

  static AttachmentMeta _attachmentFromJson(Map<String, dynamic> json) {
    return AttachmentMeta(
      id: (json['id'] as String?) ?? '',
      messageId: (json['message_id'] as String?) ?? '',
      filename: (json['filename'] as String?) ?? 'attachment',
      contentType:
          (json['content_type'] as String?) ?? 'application/octet-stream',
      sizeBytes: _asInt(json['size_bytes']),
      sha256: (json['sha256'] as String?) ?? '',
    );
  }

  static int _asInt(Object? value) {
    if (value is int) return value;
    if (value is num) return value.toInt();
    if (value is String) return int.tryParse(value) ?? 0;
    return 0;
  }

  static bool _asBool(Object? value, {bool defaultValue = false}) {
    if (value is bool) return value;
    if (value is int) return value != 0;
    if (value is String) return value == 'true' || value == '1';
    return defaultValue;
  }
}
