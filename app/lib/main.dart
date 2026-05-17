import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:uuid/uuid.dart';

import 'api/dto.dart';
import 'api/gateway_client.dart';
import 'api/providers.dart';
import 'app/app_shell.dart';
import 'app/failure_banner.dart';
import 'audio/audio_session_config.dart';
import 'briefings/briefing_model.dart';
import 'design/tokens.dart';
import 'digest/digest_model.dart';
import 'mail/gateway_mail_api.dart';
import 'mail/mail_cache_crypto.dart';
import 'mail/mail_store.dart';
import 'mail/oauth_google_client.dart';
import 'mail/sync_engine.dart';
import 'mail/token_store.dart';
import 'notifications/mail_notifications.dart';
import 'onboarding/briefing_intro.dart';
import 'onboarding/google_signin.dart';
import 'onboarding/imap_connect.dart';
import 'onboarding/onboarding_flow.dart';
import 'onboarding/venmail_signin.dart';
import 'outreach/first_contact_dialog.dart';
import 'tts/meza_tts.dart';
import 'tts/web_pcm_player_stub.dart'
    if (dart.library.html) 'tts/web_pcm_player_web.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  // Notifications channel + permissions registration. Safe to await
  // here (10-50ms) because the user benefits from a warm channel on
  // first launch when they connect a mailbox.
  await MailNotificationService.init();
  // Configure platform audio session (iOS voiceChat echo cancellation,
  // Android audio focus). Web: no-op. Fire-and-forget so a slow platform
  // call doesn't block the splash.
  unawaited(AudioSessionConfig.configure());
  runApp(const ProviderScope(child: MezaamApp()));
}

class MezaamApp extends StatelessWidget {
  const MezaamApp({super.key});

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Mezaam',
      debugShowCheckedModeBanner: false,
      theme: ThemeData(
        useMaterial3: true,
        brightness: Brightness.dark,
        scaffoldBackgroundColor: MezaColors.surfaceVoid,
        textTheme: MezaTypography.textTheme,
      ),
      builder: (context, child) => Listener(
        onPointerDown: (_) => primeWebPcmAudio(),
        child: MezaTheme(child: child ?? const SizedBox()),
      ),
      home: const _Entry(),
    );
  }
}

/// Entry state machine: voice pick → first-memory wow → steady shell.
class _Entry extends ConsumerStatefulWidget {
  const _Entry();

  @override
  ConsumerState<_Entry> createState() => _EntryState();
}

enum _Stage { onboarding, firstMoment, shell }

class _EntryState extends ConsumerState<_Entry> with WidgetsBindingObserver {
  _Stage _stage = _Stage.onboarding;
  VoicePalette? _voice;
  String _name = '';

  // Shell-facing state. A full production build moves these into
  // provider-backed state; the state machine here keeps the dev happy
  // path readable.
  List<Draft> _pendingDrafts = const <Draft>[];
  NudgeCandidate? _nudge;
  String _nudgeHandle = '';
  FailureBannerKind? _failure;
  String _userId = '';
  Timer? _mailSyncTimer;
  bool _mailSyncInFlight = false;

  /// Cached access token — set after Gmail sign-in so the briefing fetch
  /// can pass it to the gateway for real email data.
  String? _googleAccessToken;

  /// Cached IMAP form values — preserved across failed attempts so the
  /// user doesn't re-type everything. Cleared on explicit Cancel only.
  ImapInitialValues? _lastImapValues;

  /// Personality.md generated once per session from the user's inbox.
  /// Passed to every flashcard fetch + dive-in ask so Meza speaks with
  /// consistent voice and context.
  PersonalityDoc? _personality;
  bool _personalityInFlight = false;

  /// Cached briefing for the session. Reopening the sheet is instant
  /// until [_briefingCachedAt] ages out (15 min) — the inbox doesn't
  /// change fast enough to justify a re-fetch on every tap.
  BriefingSet? _cachedBriefing;
  DateTime? _briefingCachedAt;
  Future<BriefingSet?>? _briefingInFlight;
  static const _briefingTtl = Duration(minutes: 15);
  static const _stableUserIdKey = 'meza.user.id';
  static const _stableUserNameKey = 'meza.user.name';
  static const _stableVoiceKey = 'meza.user.voice';
  static const _onboardingDoneKey = 'meza.onboarding.done';
  static const _pendingServerDeleteIdsKey = 'meza.pending.server_delete_ids';

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    unawaited(_loadStableUserId());
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _mailSyncTimer?.cancel();
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) {
      unawaited(_runMailSyncCycle(triggerGateway: true));
    }
  }

  static String _mintUserId() {
    return 'user-${const Uuid().v4()}';
  }

  static VoicePalette _voiceFromIdentifier(String? id) {
    if (id == VoicePalette.voiceB.identifier) {
      return VoicePalette.voiceB;
    }
    return VoicePalette.voiceA;
  }

  Future<void> _loadStableUserId() async {
    final prefs = await SharedPreferences.getInstance();
    var id = prefs.getString(_stableUserIdKey);
    if (id == null || id.isEmpty) {
      id = _mintUserId();
      await prefs.setString(_stableUserIdKey, id);
    }
    final savedName = prefs.getString(_stableUserNameKey) ?? '';
    final savedVoice = _voiceFromIdentifier(prefs.getString(_stableVoiceKey));
    final onboardingDone = prefs.getBool(_onboardingDoneKey) ?? false;
    final tokenStore = await TokenStore.open();
    final hasStoredGoogleAccount =
        (tokenStore.readRefreshToken()?.isNotEmpty ?? false) &&
            (tokenStore.readEmail()?.isNotEmpty ?? false);
    final hasStoredVenmailAccount =
        (tokenStore.readVenmailToken()?.isNotEmpty ?? false) &&
            (tokenStore.readVenmailEmail()?.isNotEmpty ?? false);
    if (!mounted) return;
    setState(() {
      _userId = id!;
      _name = savedName;
      _voice = savedVoice;
      _googleAccessToken = tokenStore.readAccessToken();
      _stage = onboardingDone ? _Stage.shell : _Stage.onboarding;
    });
    _mailSyncTimer?.cancel();
    _mailSyncTimer = Timer.periodic(
      const Duration(minutes: 5),
      (_) => unawaited(_runMailSyncCycle(triggerGateway: false)),
    );
    unawaited(_retryPendingServerDeletes());
    if (onboardingDone) {
      if (tokenStore.readProvider() == 'venmail' || hasStoredVenmailAccount) {
        unawaited(_registerStoredVenmailAccount(syncNow: true));
        return;
      }
      if (hasStoredGoogleAccount) {
        unawaited(_registerStoredGoogleAccount(syncNow: true));
      } else {
        unawaited(_runMailSyncCycle(triggerGateway: true));
      }
    } else if (hasStoredGoogleAccount) {
      // OAuth can finish before the final onboarding CTA is tapped. Keep the
      // mailbox registered/synced so a browser refresh does not strand the
      // user in a "connected but empty" state.
      unawaited(_registerStoredGoogleAccount(syncNow: true));
    } else if (hasStoredVenmailAccount) {
      unawaited(_registerStoredVenmailAccount(syncNow: true));
    } else {
      unawaited(_runMailSyncCycle(triggerGateway: true));
    }
  }

  Future<({bool ok, String? message})> _registerStoredGoogleAccount({
    required bool syncNow,
  }) async {
    try {
      if (_userId.isEmpty) {
        return (ok: false, message: 'missing local user id');
      }
      final tokens = await TokenStore.open();
      final refresh = tokens.readRefreshToken();
      final email = tokens.readEmail();
      if (refresh == null ||
          refresh.isEmpty ||
          email == null ||
          email.isEmpty) {
        return (ok: false, message: 'missing saved Google token or email');
      }

      final access = await _freshGoogleAccessToken();
      _googleAccessToken = access;
      final client = ref.read(gatewayClientProvider);
      final account = await client.mailAccountAddRequired(
        userId: _userId,
        email: email,
        refreshToken: refresh,
        accessToken: access,
      );

      await _rememberMailAccount(account);
      if (syncNow) {
        final sync = await client.mailSyncRunRequired(userId: _userId);
        final errors = (sync['errors'] as List?)?.whereType<Object>().toList();
        if (errors != null && errors.isNotEmpty) {
          debugPrint('gmail sync completed with errors: $errors');
        }
        unawaited(client.hydrateUnderstanding(userId: _userId));
        await _runMailSyncCycle(triggerGateway: false);
      }
      return (ok: true, message: null);
    } catch (e) {
      debugPrint('gmail account registration failed: $e');
      unawaited(_reportClientLog(
        event: 'mail.register.google.failed',
        message: e.toString(),
      ));
      return (ok: false, message: _shortFailure(e));
    }
  }

  Future<({bool ok, String? message})> _registerStoredVenmailAccount({
    required bool syncNow,
  }) async {
    try {
      if (_userId.isEmpty) {
        return (ok: false, message: 'missing local user id');
      }
      final tokens = await TokenStore.open();
      final token = tokens.readVenmailToken();
      final email = tokens.readVenmailEmail();
      if (token == null || token.isEmpty || email == null || email.isEmpty) {
        return (ok: false, message: 'missing saved Venmail token or email');
      }

      final client = ref.read(gatewayClientProvider);
      final account = await client.mailAccountAddRequired(
        userId: _userId,
        email: email,
        refreshToken: token,
        provider: 'venmail',
        scope: 'inbox:read thread:read',
      );

      await _rememberMailAccount(account);
      if (syncNow) {
        final sync = await client.mailSyncRunRequired(userId: _userId);
        final errors = (sync['errors'] as List?)?.whereType<Object>().toList();
        if (errors != null && errors.isNotEmpty) {
          debugPrint('venmail sync completed with errors: $errors');
        }
        unawaited(client.hydrateUnderstanding(userId: _userId));
        await _runMailSyncCycle(triggerGateway: false);
      }
      return (ok: true, message: null);
    } catch (e) {
      debugPrint('venmail account registration failed: $e');
      unawaited(_reportClientLog(
        event: 'mail.register.venmail.failed',
        message: e.toString(),
      ));
      return (ok: false, message: _shortFailure(e));
    }
  }

  Future<void> _reportClientLog({
    required String event,
    required String message,
    Map<String, dynamic> fields = const {},
  }) async {
    await ref.read(gatewayClientProvider).clientLog(
          userId: _userId,
          event: event,
          message: message,
          fields: fields,
        );
  }

  String _shortFailure(Object e) {
    final raw = e.toString();
    return raw.length <= 180 ? raw : '${raw.substring(0, 180)}...';
  }

  Future<String?> _freshGoogleAccessToken() async {
    final tokens = await TokenStore.open();
    final refresh = tokens.readRefreshToken();
    if (refresh == null || refresh.isEmpty) {
      _googleAccessToken = tokens.readAccessToken();
      return _googleAccessToken;
    }

    try {
      final oauth = GoogleOauthClient(
        gatewayBaseUrl: ref.read(gatewayBaseUrlProvider),
      );
      final refreshed = await oauth.refresh(refreshToken: refresh);
      await tokens.write(
        accessToken: refreshed.accessToken,
        refreshToken: refreshed.refreshToken,
        email: tokens.readEmail(),
      );
      _googleAccessToken = refreshed.accessToken;
      return refreshed.accessToken;
    } catch (e) {
      debugPrint('google access token refresh failed: $e');
      _googleAccessToken = tokens.readAccessToken();
      return _googleAccessToken;
    }
  }

  Future<void> _completeOnboarding(OnboardingResult result) async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_onboardingDoneKey, true);
    await prefs.setString(_stableUserNameKey, result.name);
    await prefs.setString(_stableVoiceKey, result.palette.identifier);
    if (!mounted) return;
    setState(() {
      _voice = result.palette;
      _name = result.name;
      debugPrint('onboarding done: name=$_name');
      _stage = _Stage.shell;
    });
    final tokens = await TokenStore.open();
    if (tokens.readProvider() == 'venmail') {
      unawaited(_registerStoredVenmailAccount(syncNow: true));
    } else {
      unawaited(_registerStoredGoogleAccount(syncNow: true));
    }
  }

  Future<void> _rememberMailAccount(Map<String, dynamic>? account) async {
    if (account == null) return;
    final id = account['id'] as String?;
    final email = account['email'] as String?;
    if (id == null || id.isEmpty || email == null || email.isEmpty) return;
    final provider = (account['provider'] as String?) ?? 'gmail';
    final store = await ref.read(mailStoreProvider.future);
    await store.upsertAccount(MailAccount(
      id: id,
      email: email,
      label: switch (provider) {
        'gmail' => 'Gmail',
        'venmail' => 'Venmail',
        _ => provider.toUpperCase(),
      },
      provider: provider,
    ));
  }

  Future<void> _runMailSyncCycle({required bool triggerGateway}) async {
    if (_userId.isEmpty || _mailSyncInFlight) return;
    _mailSyncInFlight = true;
    try {
      final client = ref.read(gatewayClientProvider);
      final store = await ref.read(mailStoreProvider.future);
      final accounts = await store.listAccounts();
      if (accounts.isEmpty) return;
      if (triggerGateway) {
        await client.mailSyncRun(userId: _userId);
        unawaited(client.hydrateUnderstanding(userId: _userId));
      }
      final engine = SyncEngine(store, GatewayMailApi(client, _userId));
      for (final account in accounts) {
        await engine.sync(account.id);
      }
    } catch (e) {
      debugPrint('mail sync cycle failed: $e');
    } finally {
      _mailSyncInFlight = false;
    }
  }

  FailureBannerKind _classifyError(Object e) {
    if (e is GatewayException) {
      if (e.status == 429) return FailureBannerKind.rateLimited;
      if (e.isClientError) return FailureBannerKind.serverHiccup;
    }
    return FailureBannerKind.offline;
  }

  Future<void> _submitTurn(String text) async {
    debugPrint('user said: $text');
    final reply = await _requestTurn(text);
    if (mounted && reply != null && reply.trim().isNotEmpty) {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(reply),
          backgroundColor: MezaColors.surfaceOverlay,
        ),
      );
    }
    await _refreshPending();
  }

  /// Sends a text turn to the gateway and returns Meza's reply.
  /// Used by AppShell's intent router for ConversationIntent.
  Future<String?> _requestTurn(String text) async {
    try {
      final client = ref.read(gatewayClientProvider);
      return await client.postTurn(userId: _userId, text: text);
    } catch (e) {
      debugPrint('turn error: $e');
      return null;
    }
  }

  /// Fetches the daily digest cards from the gateway and maps them into
  /// [DigestCard] objects for the digest deck sheet.
  Future<List<DigestCard>> _fetchDigest() async {
    try {
      final token = await _freshGoogleAccessToken();
      final client = ref.read(gatewayClientProvider);
      final rawCards = await client.fetchDigest(
        userId: _userId,
        greetingName: _name.isEmpty ? null : _name,
        accessToken: token,
      );
      return rawCards.map(DigestCard.fromJson).toList();
    } catch (e) {
      debugPrint('digest fetch error: $e');
      return [];
    }
  }

  /// Ensure a personality.md exists for this user + inbox. Cheap to call
  /// repeatedly — the second call is a no-op once cached.
  Future<PersonalityDoc?> _ensurePersonality() async {
    if (_personality != null) return _personality;
    if (_personalityInFlight) return null;
    final token = await _freshGoogleAccessToken();
    final localEmails = token == null || token.isEmpty
        ? await _recentLocalEmailLite(limit: 60)
        : const <Map<String, dynamic>>[];
    if ((token == null || token.isEmpty) && localEmails.isEmpty) return null;
    _personalityInFlight = true;
    try {
      final client = ref.read(gatewayClientProvider);
      final doc = await client.buildPersonality(
        userId: _userId,
        accessToken: token ?? 'local-cache',
        emails: localEmails,
      );
      if (!mounted) return doc;
      setState(() => _personality = doc);
      return doc;
    } finally {
      _personalityInFlight = false;
    }
  }

  /// Fetch the three-card Groq briefing. Builds personality.md on first
  /// call, then caches it for the session. The briefing itself is
  /// cached for 15 minutes so reopening the sheet is instant.
  Future<BriefingSet?> _fetchBriefing() async {
    // Fresh-enough cache → instant return.
    final cached = _cachedBriefing;
    final cachedAt = _briefingCachedAt;
    if (cached != null &&
        cachedAt != null &&
        DateTime.now().difference(cachedAt) < _briefingTtl) {
      return cached;
    }
    // Coalesce concurrent calls (sheet reopened before first fetch
    // completes) onto the in-flight future.
    final pending = _briefingInFlight;
    if (pending != null) return pending;

    final f = _fetchBriefingImpl();
    _briefingInFlight = f;
    try {
      final result = await f;
      if (result != null) {
        _cachedBriefing = result;
        _briefingCachedAt = DateTime.now();
      }
      return result;
    } finally {
      _briefingInFlight = null;
    }
  }

  Future<BriefingSet?> _fetchBriefingImpl() async {
    try {
      final token = await _freshGoogleAccessToken();
      // Gmail can fetch live through its access token. IMAP/Venmail cannot, so
      // they build cards from the encrypted local cache hydrated by sync.
      final localEmails = token == null || token.isEmpty
          ? await _recentLocalEmailLite(limit: 80)
          : const <Map<String, dynamic>>[];
      if ((token == null || token.isEmpty) && localEmails.isEmpty) {
        return null;
      }

      final personality = await _ensurePersonality();
      final client = ref.read(gatewayClientProvider);
      final briefing = await client.fetchFlashcards(
        userId: _userId,
        accessToken: token ?? 'local-cache',
        personalityMd: personality?.markdown,
        emails: localEmails,
      );
      if (briefing == null) return null;
      final fallbackEmails = localEmails.isNotEmpty
          ? localEmails
          : await _recentLocalEmailLite(limit: 20);
      return await _repairSparseBriefing(briefing, fallbackEmails);
    } catch (e) {
      debugPrint('briefing fetch error: $e');
      return null;
    }
  }

  Future<BriefingSet> _repairSparseBriefing(
    BriefingSet briefing,
    List<Map<String, dynamic>> localEmails,
  ) async {
    final needsRepair = briefing.cards.any((c) => !_hasVisibleBriefing(c));
    if (!needsRepair) return briefing;

    final digestCards = await _fetchDigest();
    final repaired = briefing.cards
        .map((card) => _hasVisibleBriefing(card)
            ? card
            : _fallbackBriefingCard(card, digestCards, localEmails))
        .toList(growable: false);
    return BriefingSet(
      generatedAtUnix: briefing.generatedAtUnix,
      previousBriefingUnix: briefing.previousBriefingUnix,
      spokenIntro: briefing.spokenIntro.trim().isNotEmpty
          ? briefing.spokenIntro
          : _fallbackBriefingIntro(repaired),
      cards: repaired,
    );
  }

  bool _hasVisibleBriefing(BriefingCard card) {
    if (card.headline.trim().isNotEmpty) return true;
    if (card.body.trim().isNotEmpty) return true;
    if (card.dayBuckets.any((b) =>
        b.summary150.trim().isNotEmpty ||
        b.namedAtoms.isNotEmpty ||
        b.groupedAtoms.isNotEmpty)) {
      return true;
    }
    return false;
  }

  BriefingCard _fallbackBriefingCard(
    BriefingCard original,
    List<DigestCard> digestCards,
    List<Map<String, dynamic>> localEmails,
  ) {
    final category = original.category;
    final matches = digestCards.where((card) {
      return switch (category) {
        BriefingCategory.personal => card.kind == CardKind.lovedOnes ||
            card.kind == CardKind.reply ||
            card.kind == CardKind.peopleGap,
        BriefingCategory.career =>
          card.kind == CardKind.growthNudge || card.kind == CardKind.important,
        BriefingCategory.newsInterests => card.kind == CardKind.newsletter ||
            card.kind == CardKind.important ||
            card.kind == CardKind.bill,
      };
    }).toList(growable: false);

    final digestBody = matches
        .take(2)
        .map((c) => c.body.trim().isNotEmpty ? c.body.trim() : c.headline)
        .where((s) => s.trim().isNotEmpty)
        .join(' ');
    final localBody = localEmails
        .take(3)
        .map((m) {
          final from = (m['from_display'] as String?) ??
              (m['from_address'] as String?) ??
              'Someone';
          final subject = (m['subject'] as String?)?.trim() ?? '';
          return subject.isEmpty ? from : '$from: $subject';
        })
        .where((s) => s.trim().isNotEmpty)
        .join('; ');
    final body = digestBody.trim().isNotEmpty
        ? digestBody.trim()
        : localBody.trim().isNotEmpty
            ? localBody.trim()
            : _quietFallbackBody(category);
    final headline =
        matches.isNotEmpty && matches.first.headline.trim().isNotEmpty
            ? matches.first.headline.trim()
            : _fallbackHeadline(category);

    return BriefingCard(
      id: original.id,
      category: original.category,
      headline: headline,
      spokenLine: original.spokenLine.trim().isNotEmpty
          ? original.spokenLine
          : '$headline. $body',
      body: body,
      citedEmailIds: original.citedEmailIds,
      diveInPrompts: original.diveInPrompts.isNotEmpty
          ? original.diveInPrompts
          : const [
              'What should I do first?',
              'What can wait?',
              'Open the source'
            ],
      mood: matches.isNotEmpty ? matches.first.mood : original.mood,
      dayBuckets: original.dayBuckets,
      recommendedAction: original.recommendedAction,
    );
  }

  String _fallbackBriefingIntro(List<BriefingCard> cards) {
    final visible = cards.where(_hasVisibleBriefing).length;
    return visible == 0
        ? "I don't have a strong briefing yet. Your mailbox is still syncing."
        : "Here's what I can see from your inbox right now.";
  }

  String _fallbackHeadline(BriefingCategory category) => switch (category) {
        BriefingCategory.personal => 'Personal inbox signals',
        BriefingCategory.career => 'Career and work signals',
        BriefingCategory.newsInterests => 'News and updates',
      };

  String _quietFallbackBody(BriefingCategory category) => switch (category) {
        BriefingCategory.personal =>
          'No direct personal asks surfaced yet. As sync fills in, this card will show replies, check-ins, and people who need attention.',
        BriefingCategory.career =>
          'No clear career moves surfaced yet. Work threads and opportunities will appear here as more mail is indexed.',
        BriefingCategory.newsInterests =>
          'No strong news or newsletter cluster surfaced yet. Updates will appear here once the mailbox baseline finishes syncing.',
      };

  Future<List<Map<String, dynamic>>> _recentLocalEmailLite({
    int limit = 60,
  }) async {
    try {
      final store = await ref.read(mailStoreProvider.future);
      final accounts = await store.listAccounts();
      if (accounts.isEmpty) return const [];
      final messages = <MessageEnvelope>[];
      for (final account in accounts) {
        messages.addAll(await store.listRecentMessages(
          accountId: account.id,
          limit: limit,
          includeOutbound: false,
        ));
      }
      messages.sort((a, b) => b.sentAtMs.compareTo(a.sentAtMs));
      return messages.take(limit).map(_emailLiteJson).toList(growable: false);
    } catch (e) {
      debugPrint('local email lite build failed: $e');
      return const [];
    }
  }

  Map<String, dynamic> _emailLiteJson(MessageEnvelope m) => <String, dynamic>{
        'id': m.id,
        'thread_id': m.threadId,
        'from_display': m.effectiveDisplayName,
        'from_address': m.fromAddress,
        'subject': m.subject,
        'snippet': m.bodyPreview,
        'date_unix': m.sentAtMs ~/ 1000,
        'is_news_or_bulk': m.isBulk,
      };

  /// Voice dive-in: ask a follow-up on a briefing card and get the
  /// spoken answer back from the gateway.
  Future<String?> _askBriefing(BriefingCard card, String question) async {
    try {
      final client = ref.read(gatewayClientProvider);
      return await client.askAboutCard(
        userId: _userId,
        card: card,
        question: question,
        personalityMd: _personality?.markdown,
      );
    } catch (e) {
      debugPrint('briefing ask error: $e');
      return null;
    }
  }

  Future<void> _refreshPending() async {
    try {
      final client = ref.read(gatewayClientProvider);
      final drafts = await client.outreachPending(userId: _userId);
      if (!mounted) return;
      setState(() {
        _pendingDrafts = drafts;
        _failure = null;
      });
    } catch (e) {
      if (!mounted) return;
      setState(() => _failure = _classifyError(e));
    }
  }

  Future<void> _forgetAll() async {
    Object? remoteDeleteError;
    final deletedUserId = _userId;
    try {
      try {
        await ref.read(gatewayClientProvider).complianceDelete(
              userId: deletedUserId,
              // The in-app dialog already forced the user to type this.
              confirmPhrase: 'delete everything about me',
            );
      } catch (e) {
        remoteDeleteError = e;
        debugPrint('remote forget-all failed after local confirmation: $e');
        await _rememberPendingServerDelete(deletedUserId);
      }
      await _clearLocalMailAndTokens(dropCacheKey: true);
      final prefs = await SharedPreferences.getInstance();
      final newUserId = _mintUserId();
      await prefs.setString(_stableUserIdKey, newUserId);
      await prefs.remove(_stableUserNameKey);
      await prefs.remove(_stableVoiceKey);
      await prefs.remove(_onboardingDoneKey);
      if (!mounted) return;
      setState(() {
        _userId = newUserId;
        _name = '';
        _voice = VoicePalette.voiceA;
        _pendingDrafts = const <Draft>[];
        _nudge = null;
        _nudgeHandle = '';
        _failure = null;
        _cachedBriefing = null;
        _briefingCachedAt = null;
        _personality = null;
        _googleAccessToken = null;
        _failure = remoteDeleteError == null
            ? null
            : _classifyError(remoteDeleteError);
        _stage = _Stage.onboarding;
      });
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(remoteDeleteError == null
              ? 'gone.'
              : 'local data cleared. server cleanup needs one more try.'),
          backgroundColor: MezaColors.surfaceOverlay,
        ),
      );
    } catch (e) {
      if (!mounted) return;
      setState(() => _failure = _classifyError(e));
    }
  }

  Future<void> _disconnectMail() async {
    Object? remoteRevokeError;
    try {
      try {
        await ref
            .read(gatewayClientProvider)
            .mailAccountRevoke(userId: _userId);
      } catch (e) {
        remoteRevokeError = e;
        debugPrint('remote mail revoke failed before local disconnect: $e');
      }
      await _clearLocalMailAndTokens();
      if (!mounted) return;
      setState(() {
        _googleAccessToken = null;
        _cachedBriefing = null;
        _briefingCachedAt = null;
        _briefingInFlight = null;
        _personality = null;
        _pendingDrafts = const <Draft>[];
        _failure = remoteRevokeError == null
            ? null
            : _classifyError(remoteRevokeError);
      });
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(remoteRevokeError == null
              ? 'mail disconnected.'
              : 'mail cleared here. server disconnect needs one more try.'),
          backgroundColor: MezaColors.surfaceOverlay,
        ),
      );
    } catch (e) {
      if (!mounted) return;
      setState(() => _failure = _classifyError(e));
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(
          content: Text('could not disconnect mail. try again.'),
          backgroundColor: MezaColors.surfaceOverlay,
        ),
      );
    }
  }

  Future<void> _clearLocalMailAndTokens({bool dropCacheKey = false}) async {
    final tokens = await TokenStore.open();
    await tokens.clear();
    await _clearLocalMailState(dropCacheKey: dropCacheKey);
  }

  Future<void> _rememberPendingServerDelete(String userId) async {
    if (userId.isEmpty) return;
    final prefs = await SharedPreferences.getInstance();
    final ids =
        prefs.getStringList(_pendingServerDeleteIdsKey) ?? const <String>[];
    if (ids.contains(userId)) return;
    await prefs.setStringList(
      _pendingServerDeleteIdsKey,
      <String>[...ids, userId],
    );
  }

  Future<void> _retryPendingServerDeletes() async {
    final prefs = await SharedPreferences.getInstance();
    final ids = prefs.getStringList(_pendingServerDeleteIdsKey) ?? const [];
    if (ids.isEmpty) return;

    final remaining = <String>[];
    for (final id in ids) {
      try {
        await ref.read(gatewayClientProvider).complianceDelete(
              userId: id,
              confirmPhrase: 'delete everything about me',
            );
      } catch (e) {
        debugPrint('pending server delete retry failed for $id: $e');
        remaining.add(id);
      }
    }
    if (remaining.isEmpty) {
      await prefs.remove(_pendingServerDeleteIdsKey);
    } else {
      await prefs.setStringList(_pendingServerDeleteIdsKey, remaining);
    }
  }

  Future<void> _clearLocalMailState({bool dropCacheKey = false}) async {
    MailStore? store;
    try {
      final openedStore = await ref.read(mailStoreProvider.future);
      store = openedStore;
      await openedStore.clearAllMailData();
    } catch (e) {
      // Privacy actions must still work when the mail DB provider is already
      // wedged by SQLite open/configure errors. Blow away the cache files and
      // force Riverpod to build a clean store on the next screen read.
      debugPrint('local mail clear failed; deleting cache files: $e');
      await MailStore.deleteLocalDatabaseFiles();
      ref.invalidate(mailStoreProvider);
    }
    if (dropCacheKey) {
      try {
        await store?.close();
      } catch (e) {
        debugPrint('mail store close during key reset failed: $e');
      }
      ref.invalidate(mailStoreProvider);
      await MailCacheCrypto.clearKey();
    }
  }

  Future<void> _replaceMailConnection({bool clearTokens = true}) async {
    // New mailbox means a new privacy boundary. Revoke server sync first, then
    // wipe local mail/personality/briefing caches so an older account cannot
    // leak into cards or "who needs you" after another provider signs in.
    try {
      await ref.read(gatewayClientProvider).mailAccountRevoke(userId: _userId);
    } catch (e) {
      debugPrint('mail revoke before replacement failed: $e');
    }
    if (clearTokens) {
      await (await TokenStore.open()).clear();
    }
    await _clearLocalMailState();
    if (!mounted) return;
    setState(() {
      _googleAccessToken = null;
      _cachedBriefing = null;
      _briefingCachedAt = null;
      _briefingInFlight = null;
      _personality = null;
      _pendingDrafts = const <Draft>[];
      _failure = null;
    });
  }

  Future<void> _designateTrustees(List<String> channels) async {
    try {
      final client = ref.read(gatewayClientProvider);
      for (final ch in channels) {
        await client.recoveryDesignateTrustee(
          userId: _userId,
          channel: ch,
        );
      }
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(
          content: Text('recovery saved.'),
          backgroundColor: MezaColors.surfaceOverlay,
        ),
      );
    } catch (e) {
      if (!mounted) return;
      setState(() => _failure = _classifyError(e));
    }
  }

  @override
  Widget build(BuildContext context) {
    if (_userId.isEmpty) {
      return const Scaffold(
        backgroundColor: MezaColors.surfaceVoid,
        body: Center(
          child: CircularProgressIndicator(
            color: MezaColors.accentEmerald,
            strokeWidth: 2,
          ),
        ),
      );
    }

    return ProviderScope(
      overrides: [
        currentUserIdProvider.overrideWithValue(_userId),
        mezaTtsVoiceProvider.overrideWithValue(
          (_voice ?? VoicePalette.voiceA).identifier,
        ),
      ],
      child: Builder(builder: (context) {
        switch (_stage) {
          case _Stage.onboarding:
            return OnboardingFlow(
              onConnectMail: (provider) async {
                switch (provider) {
                  case 'gmail':
                    // Real Venmail-powered Google sign-in. Uses the
                    // gateway OAuth proxy (it holds Venmail's client
                    // secret). On success the user is signed in and
                    // the connected email is returned for display.
                    final base = ref.read(gatewayBaseUrlProvider);
                    final oauth = GoogleOauthClient(gatewayBaseUrl: base);
                    final tokens = await TokenStore.open();
                    final gsi = GoogleSignInService(
                      oauthClient: oauth,
                      tokens: tokens,
                    );
                    final result = await gsi.signIn();
                    // Ask permission for new-mail notifications as
                    // soon as the user connects a mailbox — this is
                    // the natural moment to do it.
                    if (result.ok) {
                      await _replaceMailConnection(clearTokens: false);
                      await MailNotificationService.requestPermission();
                      // Cache the access token so the briefing fetch
                      // can pass it to the gateway for real email data.
                      _googleAccessToken = tokens.readAccessToken();
                      // Register the refresh token with the server-side
                      // ingester so Gmail keeps syncing into the tenant
                      // SQLite even when the device is offline.
                      final registered =
                          await _registerStoredGoogleAccount(syncNow: true);
                      if (!registered.ok) {
                        return MailConnectResult.failure(
                          'Google signed in, but mailbox setup failed: '
                          '${registered.message ?? 'unknown error'}.',
                        );
                      }
                      // Kick off personality build in the background so
                      // the first briefing tap feels instant.
                      unawaited(_ensurePersonality());
                    }
                    return result;
                  case 'outlook':
                    return const MailConnectResult.failure(
                      'Outlook sign-in is coming soon — we need to '
                      'register our app with Microsoft first.',
                    );
                  case 'imap':
                    final gwClient = ref.read(gatewayClientProvider);
                    final creds = await showImapConnectSheet(
                      context,
                      initial: _lastImapValues,
                      gateway: gwClient,
                    );
                    if (creds == null) {
                      // Explicit cancel — clear saved values
                      setState(() => _lastImapValues = null);
                      return const MailConnectResult.failure(
                          'Sign-in cancelled.');
                    }
                    // Preserve for next attempt (cleared on success below)
                    setState(() => _lastImapValues = creds.toInitialValues());
                    await _replaceMailConnection(clearTokens: true);
                    final ok = await gwClient.mailAccountAddImap(
                      userId: _userId,
                      email: creds.email,
                      host: creds.host,
                      port: creds.port,
                      tls: creds.tls,
                      username: creds.username,
                      password: creds.password,
                    );
                    if (ok == null) {
                      return const MailConnectResult.failure(
                        "Couldn't connect with those credentials. Double-check the host/port/app password.",
                      );
                    }
                    setState(() => _lastImapValues = null);
                    await _rememberMailAccount(ok);
                    await gwClient.mailSyncRun(userId: _userId);
                    unawaited(gwClient.hydrateUnderstanding(userId: _userId));
                    await _runMailSyncCycle(triggerGateway: false);
                    return MailConnectResult.success(creds.email);
                  case 'venmail':
                    final vmClient = ref.read(gatewayClientProvider);
                    final vmResult =
                        await showVenmailSignInSheet(context, vmClient);
                    if (vmResult == null) {
                      return const MailConnectResult.failure(
                          'Sign-in cancelled.');
                    }
                    await _replaceMailConnection(clearTokens: true);
                    final tokens = await TokenStore.open();
                    await tokens.writeVenmail(
                      token: vmResult.token,
                      email: vmResult.email,
                      name: vmResult.name,
                    );
                    final registered =
                        await _registerStoredVenmailAccount(syncNow: true);
                    if (!registered.ok) {
                      return MailConnectResult.failure(
                        'Venmail signed in, but mailbox setup failed: '
                        '${registered.message ?? 'unknown error'}.',
                      );
                    }
                    unawaited(_ensurePersonality());
                    return MailConnectResult.success(vmResult.email);
                  default:
                    return const MailConnectResult.failure(
                      'Unknown provider.',
                    );
                }
              },
              onComplete: (r) => unawaited(_completeOnboarding(r)),
            );
          case _Stage.firstMoment:
            return BriefingIntro(
              voicePalette: _voice!,
              userName: _name,
              fetchCards: _fetchDigest,
              onComplete: () => setState(() => _stage = _Stage.shell),
            );
          case _Stage.shell:
            return AppShell(
              voicePalette: _voice!,
              userHandle: _name,
              pendingDrafts: _pendingDrafts,
              nudge: _nudge,
              nudgeHandle: _nudgeHandle,
              failure: _failure,
              onTurnSubmitted: _submitTurn,
              onTurnRequest: _requestTurn,
              onFetchDigest: _fetchDigest,
              onFetchBriefing: _fetchBriefing,
              onAskBriefing: _askBriefing,
              onForgetAll: _forgetAll,
              onDisconnectMail: () => unawaited(_disconnectMail()),
              onNudgeAccept: (n, h) {
                debugPrint('nudge accepted: $h');
              },
              onNudgeDismiss: () => setState(() => _nudge = null),
              onDismissFailure: () => setState(() => _failure = null),
              onFirstContact: (h) => FirstContactDialog.show(context, h),
              onRecoverySetupSubmit: (result) =>
                  _designateTrustees(result.trusteeChannels),
              onApproveDraft: (d, body) {
                debugPrint('approve draft ${d.id}: $body');
              },
              onDiscardDraft: (d) {
                debugPrint('discard draft ${d.id}');
              },
              onCheckinMicOpen: () {
                debugPrint('mic open');
              },
            );
        }
      }),
    );
  }
}
