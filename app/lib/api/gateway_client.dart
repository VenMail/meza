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
      : _dio =
            dio ?? Dio(BaseOptions(connectTimeout: const Duration(seconds: 5)));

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
        throw GatewayException(
            status: resp.statusCode ?? 0, message: 'non-map response');
      }
      return parse(data.cast<String, dynamic>());
    } on DioException catch (e) {
      final status = e.response?.statusCode ?? 0;
      final msg = e.response?.data?.toString() ?? e.message ?? 'unknown';
      throw GatewayException(status: status, message: msg);
    }
  }

  /// Small escape hatch for API adapters that live outside this file but
  /// still need the gateway's standard JSON/error handling.
  Future<Map<String, dynamic>> postJson(
    String path,
    Map<String, dynamic> body,
  ) {
    return _post(path, body, (j) => j);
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
        return cards.map((e) => (e as Map).cast<String, dynamic>()).toList();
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
    List<Map<String, dynamic>> emails = const [],
  }) async {
    try {
      return await _post(
          '/v1/personality/build',
          <String, dynamic>{
            'user_id': userId,
            'access_token': accessToken,
            if (emails.isNotEmpty) 'emails': emails,
          },
          (j) => PersonalityDoc.fromJson(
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
    int? briefingCardCap,
    List<Map<String, dynamic>> emails = const [],
  }) async {
    try {
      return await _post(
          '/v1/briefings/flashcards',
          <String, dynamic>{
            'user_id': userId,
            'access_token': accessToken,
            if (personalityMd != null && personalityMd.isNotEmpty)
              'personality_md': personalityMd,
            if (briefingCardCap != null) 'briefing_card_cap': briefingCardCap,
            if (emails.isNotEmpty) 'emails': emails,
          },
          (j) => BriefingSet.fromJson(
              (j['briefing'] as Map).cast<String, dynamic>()));
    } catch (_) {
      return null;
    }
  }

  /// Test an IMAP connection without persisting anything. Used by the
  /// IMAP setup form's "Test Connection" button.
  Future<({bool ok, String? error})> mailAccountTestImap({
    required String host,
    required String username,
    required String password,
    int port = 993,
    bool tls = true,
  }) async {
    try {
      return await _post('/v1/mail/accounts/test_imap', <String, dynamic>{
        'host': host,
        'port': port,
        'tls': tls,
        'username': username,
        'password': password,
      }, (j) {
        final ok = (j['ok'] as bool?) ?? false;
        final error = j['error'] as String?;
        return (ok: ok, error: error);
      });
    } catch (e) {
      return (ok: false, error: e.toString());
    }
  }

  /// Connect an IMAP mailbox (any provider — Fastmail, iCloud, custom
  /// host). Credentials stay encrypted at rest on the gateway via
  /// AES-GCM with the deployment master key.
  Future<Map<String, dynamic>?> mailAccountAddImap({
    required String userId,
    required String email,
    required String host,
    required String username,
    required String password,
    int port = 993,
    bool tls = true,
  }) async {
    try {
      return await _post(
          '/v1/mail/accounts/add_imap',
          <String, dynamic>{
            'user_id': userId,
            'email': email,
            'host': host,
            'port': port,
            'tls': tls,
            'username': username,
            'password': password,
          },
          (j) => j);
    } catch (_) {
      return null;
    }
  }

  /// Register a Google-OAuth'd mail account with the gateway so the
  /// server-side ingester can sync Gmail in the background. Must be
  /// called right after the client finishes the OAuth exchange.
  Future<Map<String, dynamic>?> mailAccountAdd({
    required String userId,
    required String email,
    required String refreshToken,
    String? accessToken,
    int? accessExpiresUnix,
    String provider = 'gmail',
    String scope = '',
  }) async {
    try {
      return await mailAccountAddRequired(
        userId: userId,
        email: email,
        refreshToken: refreshToken,
        accessToken: accessToken,
        accessExpiresUnix: accessExpiresUnix,
        provider: provider,
        scope: scope,
      );
    } catch (_) {
      return null;
    }
  }

  Future<Map<String, dynamic>> mailAccountAddRequired({
    required String userId,
    required String email,
    required String refreshToken,
    String? accessToken,
    int? accessExpiresUnix,
    String provider = 'gmail',
    String scope = '',
  }) {
    return _post(
        '/v1/mail/accounts/add',
        <String, dynamic>{
          'user_id': userId,
          'email': email,
          'refresh_token': refreshToken,
          if (accessToken != null) 'access_token': accessToken,
          if (accessExpiresUnix != null)
            'access_expires_unix': accessExpiresUnix,
          'provider': provider,
          'scope': scope,
        },
        (j) => j);
  }

  /// Register a Venmail Agent token with the gateway mail syncer. The token is
  /// stored server-side as the provider credential, then `/v1/mail/sync/run`
  /// pulls Venmail threads into the same delta cache as Gmail/IMAP.
  Future<Map<String, dynamic>?> mailAccountAddVenmail({
    required String userId,
    required String email,
    required String token,
  }) {
    return mailAccountAdd(
      userId: userId,
      email: email,
      refreshToken: token,
      provider: 'venmail',
      scope: 'inbox:read thread:read',
    );
  }

  /// Disable provider sync and remove server-held provider credentials.
  /// When [accountId] is omitted, all mail accounts for the user are revoked.
  Future<int> mailAccountRevoke({
    required String userId,
    String? accountId,
  }) async {
    return _post(
      '/v1/mail/accounts/revoke',
      <String, dynamic>{
        'user_id': userId,
        if (accountId != null && accountId.isNotEmpty) 'account_id': accountId,
      },
      (j) => (j['revoked'] as int?) ?? 0,
    );
  }

  /// Force a mail sync cycle for the user immediately (handy after
  /// registering a new account so the inbox hydrates fast).
  Future<Map<String, dynamic>?> mailSyncRun({required String userId}) async {
    try {
      return await mailSyncRunRequired(userId: userId);
    } catch (_) {
      return null;
    }
  }

  Future<Map<String, dynamic>> mailSyncRunRequired({
    required String userId,
  }) {
    return _post(
        '/v1/mail/sync/run',
        <String, dynamic>{
          'user_id': userId,
        },
        (j) => j);
  }

  Future<void> clientLog({
    required String userId,
    required String event,
    required String message,
    Map<String, dynamic> fields = const {},
  }) async {
    try {
      await _post(
          '/v1/client/log',
          <String, dynamic>{
            'user_id': userId,
            'event': event,
            'message': message,
            'fields': fields,
          },
          (j) => j);
    } catch (_) {
      // Diagnostics must never break the user flow.
    }
  }

  /// Search server-synced mail threads. The client still renders from its
  /// local encrypted cache; these hits provide better cross-account recall when
  /// the gateway has indexed mail that the current view has not listed yet.
  Future<List<GatewaySearchHit>> searchMail({
    required String userId,
    required String text,
    int limit = 20,
    bool onlyUnread = false,
    bool onlyInbox = false,
    bool onlyWithAttachments = false,
    String? fromContains,
    int? newerThanUnix,
    int? olderThanUnix,
  }) async {
    final q = text.trim();
    if (q.isEmpty) return const [];
    try {
      return await _post('/v1/search', <String, dynamic>{
        'user_id': userId,
        'text': q,
        'mode': 'hybrid',
        'limit': limit,
        if (onlyUnread) 'only_unread': true,
        if (onlyInbox) 'only_inbox': true,
        if (onlyWithAttachments) 'only_with_attachments': true,
        if (fromContains != null && fromContains.trim().isNotEmpty)
          'from_contains': fromContains.trim(),
        if (newerThanUnix != null) 'newer_than_unix': newerThanUnix,
        if (olderThanUnix != null) 'older_than_unix': olderThanUnix,
      }, (j) {
        final raw = (j['hits'] as List?) ?? const <Object?>[];
        return raw
            .whereType<Map<Object?, Object?>>()
            .map((m) => GatewaySearchHit.fromJson(m.cast<String, dynamic>()))
            .toList(growable: false);
      });
    } catch (_) {
      return const [];
    }
  }

  Future<List<GatewayActionPlan>> listActionPlans({
    required String userId,
    String? accountId,
    String? threadId,
    bool includeReviewed = false,
    int limit = 20,
  }) async {
    try {
      return await _post('/v1/action-plans/list', <String, dynamic>{
        'user_id': userId,
        if (accountId != null && accountId.isNotEmpty) 'account_id': accountId,
        if (threadId != null && threadId.isNotEmpty) 'thread_id': threadId,
        'include_reviewed': includeReviewed,
        'limit': limit,
      }, (j) {
        final raw = (j['plans'] as List?) ?? const <Object?>[];
        return raw
            .whereType<Map<Object?, Object?>>()
            .map((m) => GatewayActionPlan.fromJson(m.cast<String, dynamic>()))
            .toList(growable: false);
      });
    } catch (_) {
      return const [];
    }
  }

  Future<GatewayActionPlan?> plannerThreadDraft({
    required String userId,
    String? accountId,
    String? messageId,
    String? threadId,
    String? intent,
    String? tone,
  }) async {
    try {
      return await _post('/v1/planner/thread_draft', <String, dynamic>{
        'user_id': userId,
        if (accountId != null && accountId.isNotEmpty) 'account_id': accountId,
        if (messageId != null && messageId.isNotEmpty) 'message_id': messageId,
        if (threadId != null && threadId.isNotEmpty) 'thread_id': threadId,
        if (intent != null && intent.isNotEmpty) 'intent': intent,
        if (tone != null && tone.isNotEmpty) 'tone': tone,
      }, (j) {
        final raw = j['plan'];
        if (raw is! Map) return null;
        return GatewayActionPlan.fromJson(raw.cast<String, dynamic>());
      });
    } catch (_) {
      return null;
    }
  }

  Future<GatewayActionPlan?> actionPlanFeedback({
    required String userId,
    required String actionPlanId,
    required String feedbackState,
    String? note,
  }) async {
    try {
      return await _post('/v1/action-plans/feedback', <String, dynamic>{
        'user_id': userId,
        'action_plan_id': actionPlanId,
        'feedback_state': feedbackState,
        if (note != null && note.isNotEmpty) 'note': note,
      }, (j) {
        final raw = j['plan'];
        if (raw is! Map) return null;
        return GatewayActionPlan.fromJson(raw.cast<String, dynamic>());
      });
    } catch (_) {
      return null;
    }
  }

  /// Persist a durable understanding fact/profile on the gateway.
  Future<GatewayUnderstandingEntity?> upsertUnderstanding({
    required String userId,
    String? id,
    required String entityType,
    String subjectKey = '',
    String title = '',
    String body = '',
    Map<String, dynamic> attributesJson = const <String, dynamic>{},
    String? sourceMessageId,
    String? sourceThreadId,
    List<Map<String, dynamic>> citations = const <Map<String, dynamic>>[],
    Map<String, dynamic> provenanceJson = const <String, dynamic>{},
    double? confidence,
    int? lastSeenUnix,
  }) async {
    try {
      return await _post('/v1/understanding/upsert', <String, dynamic>{
        'user_id': userId,
        if (id != null && id.isNotEmpty) 'id': id,
        'entity_type': entityType,
        'subject_key': subjectKey,
        'title': title,
        'body': body,
        'attributes_json': attributesJson,
        if (sourceMessageId != null && sourceMessageId.isNotEmpty)
          'source_message_id': sourceMessageId,
        if (sourceThreadId != null && sourceThreadId.isNotEmpty)
          'source_thread_id': sourceThreadId,
        'citations': citations,
        'provenance_json': provenanceJson,
        if (confidence != null) 'confidence': confidence,
        if (lastSeenUnix != null) 'last_seen_unix': lastSeenUnix,
      }, (j) {
        final raw = j['entity'];
        if (raw is! Map) return null;
        return GatewayUnderstandingEntity.fromJson(
          raw.cast<String, dynamic>(),
        );
      });
    } catch (_) {
      return null;
    }
  }

  /// List durable understanding rows, excluding forgotten rows by default.
  Future<List<GatewayUnderstandingEntity>> listUnderstanding({
    required String userId,
    String? entityType,
    String? subjectKey,
    bool includeDeleted = false,
    int limit = 50,
  }) async {
    try {
      return await _post('/v1/understanding/list', <String, dynamic>{
        'user_id': userId,
        if (entityType != null && entityType.isNotEmpty)
          'entity_type': entityType,
        if (subjectKey != null && subjectKey.isNotEmpty)
          'subject_key': subjectKey,
        'include_deleted': includeDeleted,
        'limit': limit,
      }, (j) {
        final raw = (j['entities'] as List?) ?? const <Object?>[];
        return raw
            .whereType<Map<Object?, Object?>>()
            .map((m) => GatewayUnderstandingEntity.fromJson(
                  m.cast<String, dynamic>(),
                ))
            .toList(growable: false);
      });
    } catch (_) {
      return const [];
    }
  }

  /// Ask the gateway to derive durable, cited understanding rows from the
  /// user's synced mail cache. This is deterministic and safe to run after
  /// each provider sync; failed hydration should not block mail sync.
  Future<List<GatewayUnderstandingEntity>> hydrateUnderstanding({
    required String userId,
    int limit = 120,
    int recentDays = 90,
  }) async {
    try {
      return await _post('/v1/understanding/hydrate', <String, dynamic>{
        'user_id': userId,
        'limit': limit,
        'recent_days': recentDays,
      }, (j) {
        final raw = (j['entities'] as List?) ?? const <Object?>[];
        return raw
            .whereType<Map<Object?, Object?>>()
            .map((m) => GatewayUnderstandingEntity.fromJson(
                  m.cast<String, dynamic>(),
                ))
            .toList(growable: false);
      });
    } catch (_) {
      return const [];
    }
  }

  /// Apply a user correction/confirmation to a durable understanding row.
  Future<GatewayUnderstandingEntity?> correctUnderstanding({
    required String userId,
    required String id,
    String? title,
    String? body,
    Map<String, dynamic>? attributesJson,
    List<Map<String, dynamic>>? citations,
    Map<String, dynamic>? provenanceJson,
    double? confidence,
    String? note,
  }) async {
    try {
      return await _post('/v1/understanding/correct', <String, dynamic>{
        'user_id': userId,
        'id': id,
        if (title != null) 'title': title,
        if (body != null) 'body': body,
        if (attributesJson != null) 'attributes_json': attributesJson,
        if (citations != null) 'citations': citations,
        if (provenanceJson != null) 'provenance_json': provenanceJson,
        if (confidence != null) 'confidence': confidence,
        if (note != null && note.isNotEmpty) 'note': note,
      }, (j) {
        final raw = j['entity'];
        if (raw is! Map) return null;
        return GatewayUnderstandingEntity.fromJson(
          raw.cast<String, dynamic>(),
        );
      });
    } catch (_) {
      return null;
    }
  }

  /// Fetch the correction history for a durable understanding row.
  Future<List<GatewayUnderstandingCorrection>> listUnderstandingCorrections({
    required String userId,
    required String id,
  }) async {
    try {
      return await _post('/v1/understanding/corrections', <String, dynamic>{
        'user_id': userId,
        'id': id,
      }, (j) {
        final raw = (j['corrections'] as List?) ?? const <Object?>[];
        return raw
            .whereType<Map<Object?, Object?>>()
            .map((m) => GatewayUnderstandingCorrection.fromJson(
                  m.cast<String, dynamic>(),
                ))
            .toList(growable: false);
      });
    } catch (_) {
      return const [];
    }
  }

  /// Soft-delete an understanding row so retrieval excludes it.
  Future<bool> forgetUnderstanding({
    required String userId,
    required String id,
    String? reason,
  }) async {
    try {
      return await _post(
          '/v1/understanding/forget',
          <String, dynamic>{
            'user_id': userId,
            'id': id,
            if (reason != null && reason.isNotEmpty) 'reason': reason,
          },
          (j) => (j['ok'] as bool?) ?? false);
    } catch (_) {
      return false;
    }
  }

  /// Summarise mail in an explicit date range (classic mail view
  /// "Summarise unread in range" action). Reuses the full 7-pass
  /// pipeline, scoped to `after:<from> before:<to>` on Gmail, with
  /// optional Gmail label ids as a second filter.
  Future<BriefingSet?> summariseRange({
    required String userId,
    required String accessToken,
    required DateTime from,
    required DateTime to,
    List<String> labelIds = const [],
    String? personalityMd,
  }) async {
    try {
      return await _post(
          '/v1/briefings/summarize_range',
          <String, dynamic>{
            'user_id': userId,
            'access_token': accessToken,
            'from_unix': from.millisecondsSinceEpoch ~/ 1000,
            'to_unix': to.millisecondsSinceEpoch ~/ 1000,
            if (labelIds.isNotEmpty) 'label_ids': labelIds,
            if (personalityMd != null && personalityMd.isNotEmpty)
              'personality_md': personalityMd,
          },
          (j) => BriefingSet.fromJson(
              (j['briefing'] as Map).cast<String, dynamic>()));
    } catch (_) {
      return null;
    }
  }

  /// Acknowledge briefed emails so the dedup store hard-skips them on
  /// future runs. Safe to call with an empty list.
  Future<bool> ackBriefedItems({
    required String userId,
    required List<String> emailIds,
  }) async {
    try {
      await _post(
          '/v1/briefings/ack',
          <String, dynamic>{
            'user_id': userId,
            'email_ids': emailIds,
          },
          (_) => null);
      return true;
    } catch (_) {
      return false;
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
      return await _post(
          '/v1/briefings/ask',
          <String, dynamic>{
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
          },
          (j) => (j['spoken_answer'] as String?) ?? '');
    } catch (_) {
      return null;
    }
  }

  /// Send a download-link notification email via the gateway's
  /// Venmail SMTP relay. Returns true on success.
  Future<bool> sendDownloadLink({required String toEmail}) async {
    try {
      await _post(
          '/v1/notify/download',
          <String, dynamic>{
            'to': toEmail,
          },
          (_) => null);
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
    await _post(
        '/v1/relationships/nudges/suppress',
        <String, dynamic>{
          'user_id': userId,
          'person_id': personId,
        },
        (_) => null);
  }

  // --- M4 outreach ----------------------------------------------------

  Future<Draft> outreachDraft({
    required String userId,
    required String personId,
    required String consentGrant,
    required String body,
    required bool acknowledgeFirstContact,
  }) async {
    return _post(
        '/v1/outreach/draft',
        <String, dynamic>{
          'user_id': userId,
          'person_id': personId,
          'consent_grant': consentGrant,
          'body': body,
          'acknowledge_first_contact': acknowledgeFirstContact,
        },
        Draft.fromJson);
  }

  Future<Draft> outreachApprove({required String draftId}) async {
    return _post(
        '/v1/outreach/approve',
        <String, dynamic>{
          'draft_id': draftId,
        },
        Draft.fromJson);
  }

  Future<Draft> outreachDispatch({required String draftId}) async {
    return _post(
        '/v1/outreach/dispatch',
        <String, dynamic>{
          'draft_id': draftId,
        },
        Draft.fromJson);
  }

  Future<Draft> outreachDiscard({required String draftId}) async {
    return _post(
        '/v1/outreach/discard',
        <String, dynamic>{
          'draft_id': draftId,
        },
        Draft.fromJson);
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
    return _post(
        '/v1/checkin/plan',
        <String, dynamic>{
          'signals': <String, dynamic>{
            'hours_since_last_open': hoursSinceLastOpen,
            'local_hour': localHour,
            'user_led_open': userLedOpen,
            'nudge_queued': nudgeQueued,
            'resurface_available': resurfaceAvailable,
            'rolling_engagement': rollingEngagement,
          },
        },
        (j) =>
            CheckinPlan.fromJson((j['plan'] as Map).cast<String, dynamic>()));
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
    return _post(
        '/v1/recovery/social/designate',
        <String, dynamic>{
          'user_id': userId,
          'channel': channel,
        },
        (j) => (j['trustee'] as Map).cast<String, dynamic>());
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
    return _post(
        '/v1/recovery/quiz/generate',
        <String, dynamic>{
          'user_id': userId,
          'device_id': deviceId,
          'facts': facts,
          'decoys': decoys,
          'recent_fact_ids': recentFactIds,
          'allow_sensitive': allowSensitive,
        },
        (j) => (j['quiz'] as Map).cast<String, dynamic>());
  }

  /// GDPR/CCPA export. Returns the full `GdprExport` envelope as a map.
  Future<Map<String, dynamic>> complianceExport(
      {required String userId}) async {
    return _post(
        '/v1/compliance/export',
        <String, dynamic>{
          'user_id': userId,
        },
        (j) => (j['export'] as Map).cast<String, dynamic>());
  }

  /// Hard-delete. Requires exact confirm phrase — the client surfaces
  /// this in the settings dialog.
  Future<void> complianceDelete({
    required String userId,
    required String confirmPhrase,
  }) async {
    await _post(
        '/v1/compliance/delete',
        <String, dynamic>{
          'user_id': userId,
          'confirm_phrase': confirmPhrase,
        },
        (_) => null);
  }

  // --- Tier 2/3 mail exploration -------------------------------------

  /// Tovbase sender enrichment. Returns null when the gateway has no
  /// TOVBASE_API_KEY or the lookup fails.
  Future<Map<String, dynamic>?> tovEnrich({required String email}) async {
    try {
      final resp = await _dio.get<Object?>(
        '$baseUrl/v1/tov/enrich',
        queryParameters: {'email': email},
      );
      final data = resp.data;
      if (data is! Map) return null;
      final m = data.cast<String, dynamic>();
      final enr = m['enrichment'];
      if (enr is! Map) return null;
      return enr.cast<String, dynamic>();
    } catch (_) {
      return null;
    }
  }

  /// Full message body + attachments metadata for Tier 3 dive-in.
  Future<Map<String, dynamic>?> mailMessage({
    required String userId,
    required String messageId,
  }) async {
    try {
      final resp = await _dio.get<Object?>(
        '$baseUrl/v1/mail/messages/${Uri.encodeComponent(messageId)}',
        queryParameters: {'user_id': userId},
      );
      final data = resp.data;
      if (data is! Map) return null;
      return data.cast<String, dynamic>();
    } catch (_) {
      return null;
    }
  }

  /// Download an attachment with progress streaming.
  ///
  /// Returns a [Stream] that emits progress values from 0.0 to 1.0,
  /// then completes with the downloaded bytes. Errors are emitted as
  /// exceptions on the stream.
  Stream<double> downloadAttachment({
    required String userId,
    required String attachmentId,
  }) async* {
    final url =
        '$baseUrl/v1/attachments/${Uri.encodeComponent(userId)}/${Uri.encodeComponent(attachmentId)}/stream';

    try {
      await for (final event in _dio
          .get<ResponseBody>(
            url,
            options: Options(
              responseType: ResponseType.stream,
            ),
          )
          .asStream()) {
        final response = event.data;
        if (response == null) {
          throw StateError('Empty response');
        }

        final totalBytes = int.tryParse(
              event.headers.value('content-length') ?? '0',
            ) ??
            0;

        int receivedBytes = 0;
        await for (final chunk in response.stream) {
          receivedBytes += chunk.length;
          if (totalBytes > 0) {
            yield (receivedBytes / totalBytes).clamp(0.0, 1.0);
          }
        }

        // Ensure we emit 1.0 at completion
        yield 1.0;
      }
    } on DioException catch (e) {
      throw GatewayException(
        status: e.response?.statusCode ?? 0,
        message: e.message ?? 'Download failed',
      );
    }
  }

  // --- Skills framework ----------------------------------------------

  /// Fetch every registered skill manifest. Used by the UI to populate
  /// the skills drawer + by the voice classifier to enumerate options.
  Future<List<Map<String, dynamic>>> listSkills() async {
    try {
      final resp = await _dio.get<Object?>('$baseUrl/v1/skills/list');
      final data = resp.data;
      if (data is! Map) return const [];
      final raw = (data['skills'] as List?) ?? const [];
      return raw
          .whereType<Map<Object?, Object?>>()
          .map((m) => m.cast<String, dynamic>())
          .toList();
    } catch (_) {
      return const [];
    }
  }

  /// Enqueue a skill. The gateway either runs it immediately (passive /
  /// confirm tiers) or parks it in `awaiting_consent` for approval.
  /// Returns the created job record, or null on failure.
  Future<Map<String, dynamic>?> invokeSkill({
    required String userId,
    required String skillId,
    Map<String, dynamic> input = const {},
    String? accessToken,
  }) async {
    try {
      return await _post(
          '/v1/skills/invoke',
          <String, dynamic>{
            'user_id': userId,
            'skill_id': skillId,
            'input': input,
            if (accessToken != null && accessToken.isNotEmpty)
              'access_token': accessToken,
          },
          (j) => (j['job'] as Map).cast<String, dynamic>());
    } catch (_) {
      return null;
    }
  }

  /// Poll a single skill job for status + result.
  Future<Map<String, dynamic>?> getSkillJob({
    required String userId,
    required String jobId,
  }) async {
    try {
      return await _post(
          '/v1/skills/jobs/get',
          <String, dynamic>{
            'user_id': userId,
            'job_id': jobId,
          },
          (j) => (j['job'] as Map).cast<String, dynamic>());
    } catch (_) {
      return null;
    }
  }

  /// List the user's recent skill jobs for the activity feed.
  Future<List<Map<String, dynamic>>> recentSkillJobs({
    required String userId,
    String? skillId,
    int limit = 50,
  }) async {
    try {
      return await _post('/v1/skills/jobs/recent', <String, dynamic>{
        'user_id': userId,
        if (skillId != null) 'skill_id': skillId,
        'limit': limit,
      }, (j) {
        final raw = (j['jobs'] as List?) ?? const [];
        return raw
            .whereType<Map<Object?, Object?>>()
            .map((m) => m.cast<String, dynamic>())
            .toList();
      });
    } catch (_) {
      return const [];
    }
  }

  /// Approve an `awaiting_consent` job.
  Future<bool> approveSkillJob({
    required String userId,
    required String jobId,
  }) async {
    try {
      await _post(
          '/v1/skills/jobs/approve',
          <String, dynamic>{
            'user_id': userId,
            'job_id': jobId,
          },
          (_) => null);
      return true;
    } catch (_) {
      return false;
    }
  }

  Future<bool> cancelSkillJob({
    required String userId,
    required String jobId,
  }) async {
    try {
      await _post(
          '/v1/skills/jobs/cancel',
          <String, dynamic>{
            'user_id': userId,
            'job_id': jobId,
          },
          (_) => null);
      return true;
    } catch (_) {
      return false;
    }
  }

  // --- Opportunities --------------------------------------------------

  /// Browse the shared opportunity catalog. `kind` filters to
  /// job/grant/competition/scholarship/fellowship/event; `query` is an
  /// FTS5 search over title + org + summary + tags.
  Future<List<Map<String, dynamic>>> listOpportunities({
    String? kind,
    String? query,
    bool remoteOnly = false,
    int limit = 40,
  }) async {
    try {
      return await _post('/v1/opportunities/list', <String, dynamic>{
        if (kind != null && kind.isNotEmpty) 'kind': kind,
        if (query != null && query.isNotEmpty) 'query': query,
        if (remoteOnly) 'remote_only': true,
        'limit': limit,
      }, (j) {
        final raw = (j['opportunities'] as List?) ?? const [];
        return raw
            .whereType<Map<Object?, Object?>>()
            .map((m) => m.cast<String, dynamic>())
            .toList();
      });
    } catch (_) {
      return const [];
    }
  }

  /// Mark an opportunity with per-user state: `saved`, `hidden`,
  /// `applied`, `rejected`, or `new` to clear.
  Future<bool> saveOpportunity({
    required String userId,
    required String opportunityId,
    required String status,
  }) async {
    try {
      await _post(
          '/v1/opportunities/save',
          <String, dynamic>{
            'user_id': userId,
            'opportunity_id': opportunityId,
            'status': status,
          },
          (_) => null);
      return true;
    } catch (_) {
      return false;
    }
  }

  // --- Venmail OTP auth ---------------------------------------------------

  /// Request a one-time code for the given Venmail email.
  /// Returns true when the email was found and the code was sent.
  Future<bool> venMailRequestOtp({required String email}) async {
    return _post(
        '/v1/oauth/venmail/request-otp',
        <String, dynamic>{
          'email': email,
        },
        (j) => (j['ok'] as bool?) ?? false);
  }

  /// Exchange email + OTP for a Venmail JWT token.
  /// Returns null on failure (wrong code, expired, etc.).
  Future<VenmailTokens?> venMailVerifyOtp({
    required String email,
    required String otp,
  }) async {
    try {
      return await _post(
          '/v1/oauth/venmail/verify-otp',
          <String, dynamic>{
            'email': email,
            'otp': otp,
          },
          (j) => VenmailTokens(
                token: j['token'] as String,
                email: j['email'] as String,
                name: (j['name'] as String?) ?? '',
              ));
    } catch (_) {
      return null;
    }
  }

  // --- Autonomy ledger --------------------------------------------------

  /// Recent actions Mezaam took without a per-message click.
  Future<List<GatewayAutonomousAction>> autonomousLog({
    required String userId,
    int limit = 50,
  }) async {
    return _post(
      '/v1/autonomous/log',
      <String, dynamic>{
        'user_id': userId,
        'limit': limit,
      },
      (j) {
        final rows = (j['actions'] as List?) ?? const <Object?>[];
        return rows
            .whereType<Map<Object?, Object?>>()
            .map((m) => GatewayAutonomousAction.fromJson(
                  m.cast<String, dynamic>(),
                ))
            .toList(growable: false);
      },
    );
  }

  /// Mark a ledger entry undone when its undo window is still open.
  Future<GatewayAutonomousUndoResult> autonomousUndo({
    required String userId,
    required String actionId,
  }) {
    return _post(
      '/v1/autonomous/undo',
      <String, dynamic>{
        'user_id': userId,
        'action_id': actionId,
      },
      GatewayAutonomousUndoResult.fromJson,
    );
  }

  /// Teach the autonomy ledger whether a logged action was useful.
  Future<bool> autonomousFeedback({
    required String userId,
    required String actionId,
    required String feedbackState,
    String? feedbackNote,
  }) async {
    try {
      final result = await _post(
        '/v1/autonomous/feedback',
        <String, dynamic>{
          'user_id': userId,
          'action_id': actionId,
          'feedback_state': feedbackState,
          if (feedbackNote != null) 'feedback_note': feedbackNote,
        },
        (j) => (j['ok'] as bool?) ?? false,
      );
      return result;
    } catch (_) {
      return false;
    }
  }

  /// Send feedback when user skips a recommended action.
  /// Used by the recommendation engine to learn user preferences.
  Future<bool> analyticsFeedback({
    required String userId,
    required String action,
    required String contextJson,
  }) async {
    try {
      await _post(
          '/v1/analytics/feedback',
          <String, dynamic>{
            'user_id': userId,
            'action': action,
            'context': contextJson,
            'timestamp': DateTime.now().toIso8601String(),
          },
          (_) => null);
      return true;
    } catch (_) {
      return false;
    }
  }
}

/// Tokens returned after a successful Venmail OTP verification.
class VenmailTokens {
  const VenmailTokens({
    required this.token,
    required this.email,
    required this.name,
  });

  final String token;
  final String email;
  final String name;
}

class GatewayUnderstandingEntity {
  const GatewayUnderstandingEntity({
    required this.id,
    required this.entityType,
    required this.subjectKey,
    required this.title,
    required this.body,
    required this.attributesJson,
    this.sourceMessageId,
    this.sourceThreadId,
    required this.citations,
    required this.provenanceJson,
    required this.confidence,
    required this.status,
    this.correctionOfId,
    this.correctedBy,
    required this.createdAt,
    required this.updatedAt,
    required this.lastSeenAt,
    this.deletedAt,
    this.deleteReason,
  });

  final String id;
  final String entityType;
  final String subjectKey;
  final String title;
  final String body;
  final Map<String, dynamic> attributesJson;
  final String? sourceMessageId;
  final String? sourceThreadId;
  final List<Map<String, dynamic>> citations;
  final Map<String, dynamic> provenanceJson;
  final double confidence;
  final String status;
  final String? correctionOfId;
  final String? correctedBy;
  final DateTime createdAt;
  final DateTime updatedAt;
  final DateTime lastSeenAt;
  final DateTime? deletedAt;
  final String? deleteReason;

  factory GatewayUnderstandingEntity.fromJson(Map<String, dynamic> j) {
    return GatewayUnderstandingEntity(
      id: (j['id'] as String?) ?? '',
      entityType: (j['entity_type'] as String?) ?? '',
      subjectKey: (j['subject_key'] as String?) ?? '',
      title: (j['title'] as String?) ?? '',
      body: (j['body'] as String?) ?? '',
      attributesJson: _asStringMap(j['attributes_json']),
      sourceMessageId: j['source_message_id'] as String?,
      sourceThreadId: j['source_thread_id'] as String?,
      citations: _asMapList(j['citations']),
      provenanceJson: _asStringMap(j['provenance_json']),
      confidence: _asDouble(j['confidence']),
      status: (j['status'] as String?) ?? 'active',
      correctionOfId: j['correction_of_id'] as String?,
      correctedBy: j['corrected_by'] as String?,
      createdAt: _unixDate(j['created_at_unix']),
      updatedAt: _unixDate(j['updated_at_unix']),
      lastSeenAt: _unixDate(j['last_seen_unix']),
      deletedAt:
          j['deleted_at_unix'] == null ? null : _unixDate(j['deleted_at_unix']),
      deleteReason: j['delete_reason'] as String?,
    );
  }
}

class GatewayUnderstandingCorrection {
  const GatewayUnderstandingCorrection({
    required this.id,
    required this.entityId,
    required this.correctionType,
    required this.beforeJson,
    required this.afterJson,
    this.note,
    required this.createdAt,
  });

  final String id;
  final String entityId;
  final String correctionType;
  final Map<String, dynamic> beforeJson;
  final Map<String, dynamic> afterJson;
  final String? note;
  final DateTime createdAt;

  factory GatewayUnderstandingCorrection.fromJson(Map<String, dynamic> j) {
    return GatewayUnderstandingCorrection(
      id: (j['id'] as String?) ?? '',
      entityId: (j['entity_id'] as String?) ?? '',
      correctionType: (j['correction_type'] as String?) ?? '',
      beforeJson: _asStringMap(j['before_json']),
      afterJson: _asStringMap(j['after_json']),
      note: j['note'] as String?,
      createdAt: _unixDate(j['created_at_unix']),
    );
  }
}

class GatewayAutonomousAction {
  const GatewayAutonomousAction({
    required this.id,
    required this.kind,
    this.mailId,
    required this.payloadJson,
    required this.executedAt,
    required this.undoableUntil,
    this.undoneAt,
    this.triggerSource = 'unknown',
    this.citationsJson = '[]',
    this.risk = 'low',
    this.confidence = 1.0,
    this.modelVersion,
    this.providerRequestId,
    this.providerResultJson = '{}',
    this.undoAvailable = false,
    this.feedbackState = 'unreviewed',
    this.feedbackNote,
  });

  final String id;
  final String kind;
  final String? mailId;
  final String payloadJson;
  final DateTime executedAt;
  final DateTime undoableUntil;
  final DateTime? undoneAt;
  final String triggerSource;
  final String citationsJson;
  final String risk;
  final double confidence;
  final String? modelVersion;
  final String? providerRequestId;
  final String providerResultJson;
  final bool undoAvailable;
  final String feedbackState;
  final String? feedbackNote;

  factory GatewayAutonomousAction.fromJson(Map<String, dynamic> j) {
    DateTime unix(Object? v) {
      final seconds = switch (v) {
        final int n => n,
        final num n => n.toInt(),
        final String s => int.tryParse(s) ?? 0,
        _ => 0,
      };
      return DateTime.fromMillisecondsSinceEpoch(seconds * 1000);
    }

    return GatewayAutonomousAction(
      id: (j['id'] as String?) ?? '',
      kind: (j['kind'] as String?) ?? 'unknown',
      mailId: j['mail_id'] as String?,
      payloadJson: (j['payload_json'] as String?) ?? '{}',
      executedAt: unix(j['executed_at_unix']),
      undoableUntil: unix(j['undoable_until_unix']),
      undoneAt: j['undone_at_unix'] == null ? null : unix(j['undone_at_unix']),
      triggerSource: (j['trigger_source'] as String?) ?? 'unknown',
      citationsJson: (j['citations_json'] as String?) ?? '[]',
      risk: (j['risk'] as String?) ?? 'low',
      confidence: switch (j['confidence']) {
        final num n => n.toDouble(),
        final String s => double.tryParse(s) ?? 1.0,
        _ => 1.0,
      },
      modelVersion: j['model_version'] as String?,
      providerRequestId: j['provider_request_id'] as String?,
      providerResultJson: (j['provider_result_json'] as String?) ?? '{}',
      undoAvailable: switch (j['undo_available']) {
        final bool b => b,
        final int n => n != 0,
        final num n => n.toInt() != 0,
        final String s => s == '1' || s.toLowerCase() == 'true',
        _ => false,
      },
      feedbackState: (j['feedback_state'] as String?) ?? 'unreviewed',
      feedbackNote: j['feedback_note'] as String?,
    );
  }
}

class GatewayAutonomousUndoResult {
  const GatewayAutonomousUndoResult({
    required this.ok,
    required this.alreadyUndone,
    required this.expired,
  });

  final bool ok;
  final bool alreadyUndone;
  final bool expired;

  factory GatewayAutonomousUndoResult.fromJson(Map<String, dynamic> j) {
    return GatewayAutonomousUndoResult(
      ok: (j['ok'] as bool?) ?? false,
      alreadyUndone: (j['already_undone'] as bool?) ?? false,
      expired: (j['expired'] as bool?) ?? false,
    );
  }
}

class GatewayActionPlan {
  final ActionPlan plan;
  final String? plannerRunId;
  final String? accountId;
  final String? threadId;
  final String? messageId;
  final int createdAtUnix;
  final int updatedAtUnix;

  const GatewayActionPlan({
    required this.plan,
    this.plannerRunId,
    this.accountId,
    this.threadId,
    this.messageId,
    required this.createdAtUnix,
    required this.updatedAtUnix,
  });

  factory GatewayActionPlan.fromJson(Map<String, dynamic> j) {
    return GatewayActionPlan(
      plan: ActionPlan.fromJson(j),
      plannerRunId: j['planner_run_id'] as String?,
      accountId: j['account_id'] as String?,
      threadId: j['thread_id'] as String?,
      messageId: j['message_id'] as String?,
      createdAtUnix: _asInt(j['created_at_unix']),
      updatedAtUnix: _asInt(j['updated_at_unix']),
    );
  }
}

/// Thread-level hit returned by `/v1/search`.
class GatewaySearchHit {
  const GatewaySearchHit({
    required this.threadId,
    required this.subjectSummary,
    required this.fromDomain,
    this.counterpartyLabel,
    required this.daysAgo,
    required this.score,
    required this.matchedVia,
    this.why,
    this.citation,
    this.labels = const <String>[],
  });

  final String threadId;
  final String subjectSummary;
  final String fromDomain;
  final String? counterpartyLabel;
  final int daysAgo;
  final double score;
  final String matchedVia;
  final String? why;
  final String? citation;
  final List<String> labels;

  factory GatewaySearchHit.fromJson(Map<String, dynamic> json) {
    final via = (json['matched_via'] as Map?)?.cast<String, dynamic>();
    final rawLabels = (json['labels'] as List?) ?? const <Object?>[];
    return GatewaySearchHit(
      threadId: (json['thread_id'] as String?) ?? '',
      subjectSummary: (json['subject_summary'] as String?) ?? '',
      fromDomain: (json['from_domain'] as String?) ?? '',
      counterpartyLabel: json['counterparty_label'] as String?,
      daysAgo: _asInt(json['days_ago']),
      score: _asDouble(json['score']),
      matchedVia: _viaLabel(via),
      why: json['why'] as String?,
      citation: json['citation'] as String?,
      labels: rawLabels.whereType<String>().toList(growable: false),
    );
  }

  static String _viaLabel(Map<String, dynamic>? via) {
    if (via == null) return 'search';
    final fullText = via['full_text'] == true;
    final fuzzy = via['fuzzy'] == true;
    final semantic = via['semantic'] == true;
    if (fullText && fuzzy && semantic) return 'hybrid';
    if (fullText && fuzzy) return 'keyword + fuzzy';
    if (fullText) return 'keyword';
    if (fuzzy) return 'fuzzy';
    if (semantic) return 'semantic';
    return 'search';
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

int _asInt(Object? value) {
  if (value is int) return value;
  if (value is num) return value.toInt();
  if (value is String) return int.tryParse(value) ?? 0;
  return 0;
}

double _asDouble(Object? value) {
  if (value is double) return value;
  if (value is num) return value.toDouble();
  if (value is String) return double.tryParse(value) ?? 0;
  return 0;
}

DateTime _unixDate(Object? value) {
  final seconds = _asInt(value);
  return DateTime.fromMillisecondsSinceEpoch(seconds * 1000);
}

Map<String, dynamic> _asStringMap(Object? value) {
  if (value is Map<Object?, Object?>) return value.cast<String, dynamic>();
  return const <String, dynamic>{};
}

List<Map<String, dynamic>> _asMapList(Object? value) {
  final raw = value is List ? value : const <Object?>[];
  return raw
      .whereType<Map<Object?, Object?>>()
      .map((m) => m.cast<String, dynamic>())
      .toList(growable: false);
}
