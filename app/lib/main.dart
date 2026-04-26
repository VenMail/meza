import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'api/dto.dart';
import 'api/gateway_client.dart';
import 'api/providers.dart';
import 'app/app_shell.dart';
import 'audio/audio_session_config.dart';
import 'app/failure_banner.dart';
import 'briefings/briefing_model.dart';
import 'design/tokens.dart';
import 'digest/digest_model.dart';
import 'mail/oauth_google_client.dart';
import 'mail/token_store.dart';
import 'notifications/mail_notifications.dart';
import 'onboarding/briefing_intro.dart';
import 'onboarding/google_signin.dart';
import 'onboarding/imap_connect.dart';
import 'onboarding/onboarding_flow.dart';
import 'onboarding/venmail_signin.dart';
import 'outreach/first_contact_dialog.dart';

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
      builder: (context, child) => MezaTheme(child: child ?? const SizedBox()),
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

class _EntryState extends ConsumerState<_Entry> {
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
  final String _userId = _mintDevUserId();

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

  static String _mintDevUserId() {
    // Dev-only: the production path mints via platform secure-random
    // plus attestation. This is deterministic-per-launch.
    final now = DateTime.now().microsecondsSinceEpoch;
    return 'dev-${now.toRadixString(16)}';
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
    await _requestTurn(text);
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
      // Try to read the token from the store if not cached.
      if (_googleAccessToken == null) {
        final store = await TokenStore.open();
        _googleAccessToken = store.readAccessToken();
      }
      final client = ref.read(gatewayClientProvider);
      final rawCards = await client.fetchDigest(
        userId: _userId,
        greetingName: _name.isEmpty ? null : _name,
        accessToken: _googleAccessToken,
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
    _googleAccessToken ??= (await TokenStore.open()).readAccessToken();
    final token = _googleAccessToken;
    if (token == null || token.isEmpty) return null;
    _personalityInFlight = true;
    try {
      final client = ref.read(gatewayClientProvider);
      final doc = await client.buildPersonality(
        userId: _userId,
        accessToken: token,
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
      _googleAccessToken ??= (await TokenStore.open()).readAccessToken();
      final token = _googleAccessToken;
      if (token == null || token.isEmpty) return null;

      final personality = await _ensurePersonality();
      final client = ref.read(gatewayClientProvider);
      return await client.fetchFlashcards(
        userId: _userId,
        accessToken: token,
        personalityMd: personality?.markdown,
      );
    } catch (e) {
      debugPrint('briefing fetch error: $e');
      return null;
    }
  }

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
    try {
      await ref.read(gatewayClientProvider).complianceDelete(
            userId: _userId,
            // The in-app dialog already forced the user to type this.
            confirmPhrase: 'delete everything about me',
          );
      if (!mounted) return;
      setState(() {
        _pendingDrafts = const <Draft>[];
        _nudge = null;
        _nudgeHandle = '';
        _failure = null;
        _cachedBriefing = null;
        _briefingCachedAt = null;
        _personality = null;
      });
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(
          content: Text('gone.'),
          backgroundColor: MezaColors.surfaceOverlay,
        ),
      );
    } catch (e) {
      if (!mounted) return;
      setState(() => _failure = _classifyError(e));
    }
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
    return ProviderScope(
      overrides: [currentUserIdProvider.overrideWithValue(_userId)],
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
                      await MailNotificationService.requestPermission();
                      // Cache the access token so the briefing fetch
                      // can pass it to the gateway for real email data.
                      _googleAccessToken = tokens.readAccessToken();
                      // Register the refresh token with the server-side
                      // ingester so Gmail keeps syncing into the tenant
                      // SQLite even when the device is offline.
                      final refresh = tokens.readRefreshToken();
                      final email = tokens.readEmail();
                      if (refresh != null && refresh.isNotEmpty &&
                          email != null && email.isNotEmpty) {
                        final client = ref.read(gatewayClientProvider);
                        final userId = ref.read(currentUserIdProvider);
                        unawaited(
                          client
                              .mailAccountAdd(
                                userId: userId,
                                email: email,
                                refreshToken: refresh,
                                accessToken: _googleAccessToken,
                              )
                              .then((_) => client.mailSyncRun(userId: userId)),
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
                      return const MailConnectResult.failure('Sign-in cancelled.');
                    }
                    // Preserve for next attempt (cleared on success below)
                    setState(() => _lastImapValues = creds.toInitialValues());
                    final imapUserId = ref.read(currentUserIdProvider);
                    final ok = await gwClient.mailAccountAddImap(
                      userId: imapUserId,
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
                    unawaited(gwClient.mailSyncRun(userId: imapUserId));
                    return MailConnectResult.success(creds.email);
                  case 'venmail':
                    final vmClient = ref.read(gatewayClientProvider);
                    final vmResult = await showVenmailSignInSheet(context, vmClient);
                    if (vmResult == null) {
                      return const MailConnectResult.failure('Sign-in cancelled.');
                    }
                    return MailConnectResult.success(vmResult.email);
                  default:
                    return const MailConnectResult.failure(
                      'Unknown provider.',
                    );
                }
              },
              onComplete: (r) => setState(() {
                _voice = r.palette;
                _name = r.name;
                debugPrint('onboarding done: name=$_name');
                _stage = _Stage.firstMoment;
              }),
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
