import 'package:dio/dio.dart';

import '../briefings/briefing_model.dart';
import 'dto.dart';

/// Thin client over the Rust gateway HTTP surface.
///
/// Every endpoint is a single POST with a typed body + typed response.
/// Errors surface as [GatewayException] with the HTTP status + server
/// message so the caller can branch on 400 (client fixable) vs 5xx
/// (retry-able). No streaming here — WebRTC/WS lands with the voice slice.
class GatewayClient {
  GatewayClient({Dio? dio, this.baseUrl = 'http://127.0.0.1:8080'})
      : _dio = dio ?? Dio(BaseOptions(connectTimeout: const Duration(seconds: 5)));

  final Dio _dio;
  final String baseUrl;

  Future<T> _post<T>(
    String path,
    Map<String, dynamic> body,
    T Function(Map<String, dynamic>) parse,
  ) async {
    try {
      final resp = await _dio.post<Object?>(
        '$baseUrl$path',
        data: body,
        options: Options(
          contentType: 'application/json',
          responseType: ResponseType.json,
        ),
      );
      final data = resp.data;
      if (data is! Map) {
        throw GatewayException(status: resp.statusCode ?? 0, message: 'non-map response');
      }
      return parse(data.cast<String, dynamic>());
    } on DioException catch (e) {
      final status = e.response?.statusCode ?? 0;
      final msg = e.response?.data?.toString() ?? e.message ?? 'unknown';
      throw GatewayException(status: status, message: msg);
    }
  }

  // --- M1 companion turn ----------------------------------------------

  /// Send a single conversational turn and return Meza's reply text.
  /// Returns `null` if the gateway is unreachable or returns an error.
  Future<String?> postTurn({
    required String userId,
    required String text,
  }) async {
    try {
      return await _post('/v1/turn', <String, dynamic>{
        'turn': <String, dynamic>{
          'user_id': userId,
          'text': text,
          'context_window_hash': '',
          'memory_version': 0,
        },
        'retrieval': null,
      }, (j) {
        final turnJson = (j['turn'] as Map?)?.cast<String, dynamic>();
        return (turnJson?['text'] as String?) ?? '';
      });
    } catch (_) {
      return null;
    }
  }

  /// Request a news/email digest briefing from the gateway.
  ///
  /// When [accessToken] is provided, the gateway fetches real Gmail messages
  /// and triages them into briefing cards. Without it, welcome cards are
  /// returned for the initial onboarding experience.
  Future<List<Map<String, dynamic>>> fetchDigest({
    required String userId,
    String? greetingName,
    String? accessToken,
  }) async {
    try {
      return await _post('/v1/digest/generate', <String, dynamic>{
        'user_id': userId,
        if (greetingName != null && greetingName.isNotEmpty)
          'greeting_name': greetingName,
        if (accessToken != null && accessToken.isNotEmpty)
          'access_token': accessToken,
      }, (j) {
        final cards = (j['cards'] as List?)?.cast<Object?>() ?? [];
        return cards
            .map((e) => (e as Map).cast<String, dynamic>())
            .toList();
      });
    } catch (_) {
      return [];
    }
  }

  // --- Personality + flashcard briefings -----------------------------

  /// Build a personality.md by searching the user's Gmail for important,
  /// non-bulk mail + the most recent 40 messages, and asking Groq to
  /// distill a profile. Returns null if the gateway can't reach Gmail
  /// or Groq; caller renders a retry banner.
  Future<PersonalityDoc?> buildPersonality({
    required String userId,
    required String accessToken,
  }) async {
    try {
      return await _post('/v1/personality/build', <String, dynamic>{
        'user_id': userId,
        'access_token': accessToken,
      }, (j) => PersonalityDoc.fromJson(
          (j['personality'] as Map).cast<String, dynamic>()));
    } catch (_) {
      return null;
    }
  }

  /// Fetch three flashcard briefings (news / relationships / career)
  /// from the gateway. The gateway pulls the latest 20 Gmail messages
  /// and feeds them + the supplied personality.md to Groq.
  Future<BriefingSet?> fetchFlashcards({
    required String userId,
    required String accessToken,
    String? personalityMd,
  }) async {
    try {
      return await _post('/v1/briefings/flashcards', <String, dynamic>{
        'user_id': userId,
        'access_token': accessToken,
        if (personalityMd != null && personalityMd.isNotEmpty)
          'personality_md': personalityMd,
      }, (j) =>
          BriefingSet.fromJson((j['briefing'] as Map).cast<String, dynamic>()));
    } catch (_) {
      return null;
    }
  }

  /// Ask a follow-up question on a specific briefing card. Meza answers
  /// in ≤40 spoken words grounded in the card's cited emails.
  Future<String?> askAboutCard({
    required String userId,
    required BriefingCard card,
    required String question,
    String? personalityMd,
  }) async {
    try {
      return await _post('/v1/briefings/ask', <String, dynamic>{
        'user_id': userId,
        'card': <String, dynamic>{
          'id': card.id,
          'category': card.category.name,
          'headline': card.headline,
          'spoken_line': card.spokenLine,
          'body': card.body,
          'cited_email_ids': card.citedEmailIds,
          'dive_in_prompts': card.diveInPrompts,
          'mood': 0,
        },
        'question': question,
        if (personalityMd != null && personalityMd.isNotEmpty)
          'personality_md': personalityMd,
      }, (j) => (j['spoken_answer'] as String?) ?? '');
    } catch (_) {
      return null;
    }
  }

  /// Send a download-link notification email via the gateway's
  /// Venmail SMTP relay. Returns true on success.
  Future<bool> sendDownloadLink({required String toEmail}) async {
    try {
      await _post('/v1/notify/download', <String, dynamic>{
        'to': toEmail,
      }, (_) => null);
      return true;
    } catch (_) {
      return false;
    }
  }

  // --- M4 relationships -----------------------------------------------

  /// Asks the gateway whether there's a nudge worth surfacing right now.
  /// Returns `null` when the emergent scheduler says silence — which is
  /// the common case and MUST be treated as "just do nothing".
  Future<NudgeCandidate?> nudgeNext({required String userId}) async {
    return _post('/v1/relationships/nudges/next', <String, dynamic>{
      'user_id': userId,
    }, (j) {
      final nudge = j['nudge'];
      if (nudge == null) return null;
      return NudgeCandidate.fromJson((nudge as Map).cast<String, dynamic>());
    });
  }

  /// Records that the user dismissed a nudge — Meza stays quiet about
  /// that person for 24h.
  Future<void> nudgeSuppress({
    required String userId,
    required String personId,
  }) async {
    await _post('/v1/relationships/nudges/suppress', <String, dynamic>{
      'user_id': userId,
      'person_id': personId,
    }, (_) => null);
  }

  // --- M4 outreach ----------------------------------------------------

  Future<Draft> outreachDraft({
    required String userId,
    required String personId,
    required String consentGrant,
    required String body,
    required bool acknowledgeFirstContact,
  }) async {
    return _post('/v1/outreach/draft', <String, dynamic>{
      'user_id': userId,
      'person_id': personId,
      'consent_grant': consentGrant,
      'body': body,
      'acknowledge_first_contact': acknowledgeFirstContact,
    }, Draft.fromJson);
  }

  Future<Draft> outreachApprove({required String draftId}) async {
    return _post('/v1/outreach/approve', <String, dynamic>{
      'draft_id': draftId,
    }, Draft.fromJson);
  }

  Future<Draft> outreachDispatch({required String draftId}) async {
    return _post('/v1/outreach/dispatch', <String, dynamic>{
      'draft_id': draftId,
    }, Draft.fromJson);
  }

  Future<Draft> outreachDiscard({required String draftId}) async {
    return _post('/v1/outreach/discard', <String, dynamic>{
      'draft_id': draftId,
    }, Draft.fromJson);
  }

  Future<List<Draft>> outreachPending({required String userId}) async {
    return _post('/v1/outreach/pending', <String, dynamic>{
      'user_id': userId,
    }, (j) {
      final raw = (j['drafts'] as List).cast<Object?>();
      return raw
          .map((e) => Draft.fromJson((e as Map).cast<String, dynamic>()))
          .toList();
    });
  }

  // --- M5 immersive loop ---------------------------------------------

  Future<CheckinPlan> checkinPlan({
    required double hoursSinceLastOpen,
    required int localHour,
    required bool userLedOpen,
    required bool nudgeQueued,
    required bool resurfaceAvailable,
    required double rollingEngagement,
  }) async {
    return _post('/v1/checkin/plan', <String, dynamic>{
      'signals': <String, dynamic>{
        'hours_since_last_open': hoursSinceLastOpen,
        'local_hour': localHour,
        'user_led_open': userLedOpen,
        'nudge_queued': nudgeQueued,
        'resurface_available': resurfaceAvailable,
        'rolling_engagement': rollingEngagement,
      },
    }, (j) => CheckinPlan.fromJson((j['plan'] as Map).cast<String, dynamic>()));
  }

  /// Asks the server to pick a memory to resurface. `candidates` is the
  /// full decrypted-on-device candidate set; the server does the
  /// scoring + suppression + day-cap enforcement but never sees plaintext.
  Future<ResurfacePick?> resurface({
    required String userId,
    required String mood,
    required List<Map<String, dynamic>> candidates,
  }) async {
    return _post('/v1/resurface', <String, dynamic>{
      'user_id': userId,
      'mood': mood,
      'candidates': candidates,
    }, (j) {
      final pick = j['pick'];
      if (pick == null) return null;
      return ResurfacePick.fromJson((pick as Map).cast<String, dynamic>());
    });
  }

  // --- M6 recovery + compliance ---------------------------------------

  /// Designate a new trusted contact for social recovery. Server returns
  /// a `Trustee` record (no identifying info — just id + channel).
  Future<Map<String, dynamic>> recoveryDesignateTrustee({
    required String userId,
    required String channel,
  }) async {
    return _post('/v1/recovery/social/designate', <String, dynamic>{
      'user_id': userId,
      'channel': channel,
    }, (j) => (j['trustee'] as Map).cast<String, dynamic>());
  }

  /// Generate a quiz. Client supplies candidate facts + decoy person ids.
  Future<Map<String, dynamic>> recoveryQuizGenerate({
    required String userId,
    required String deviceId,
    required List<Map<String, dynamic>> facts,
    required List<String> decoys,
    List<String> recentFactIds = const <String>[],
    bool allowSensitive = false,
  }) async {
    return _post('/v1/recovery/quiz/generate', <String, dynamic>{
      'user_id': userId,
      'device_id': deviceId,
      'facts': facts,
      'decoys': decoys,
      'recent_fact_ids': recentFactIds,
      'allow_sensitive': allowSensitive,
    }, (j) => (j['quiz'] as Map).cast<String, dynamic>());
  }

  /// GDPR/CCPA export. Returns the full `GdprExport` envelope as a map.
  Future<Map<String, dynamic>> complianceExport({required String userId}) async {
    return _post('/v1/compliance/export', <String, dynamic>{
      'user_id': userId,
    }, (j) => (j['export'] as Map).cast<String, dynamic>());
  }

  /// Hard-delete. Requires exact confirm phrase — the client surfaces
  /// this in the settings dialog.
  Future<void> complianceDelete({
    required String userId,
    required String confirmPhrase,
  }) async {
    await _post('/v1/compliance/delete', <String, dynamic>{
      'user_id': userId,
      'confirm_phrase': confirmPhrase,
    }, (_) => null);
  }
}

/// Exception type for every gateway failure. Callers branch on [status].
class GatewayException implements Exception {
  GatewayException({required this.status, required this.message});

  final int status;
  final String message;

  /// Whether this is a 4xx — client-fixable. Useful for UI decisions
  /// ("show the user this message" vs "retry quietly").
  bool get isClientError => status >= 400 && status < 500;

  @override
  String toString() => 'GatewayException($status): $message';
}
