import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../api/dto.dart';
import '../api/gateway_client.dart';
import '../api/providers.dart';
import '../briefings/autonomous_audit.dart';
import '../briefings/briefing_deck.dart';
import '../briefings/briefing_model.dart';
import '../briefings/briefing_scroll_view.dart';
import '../briefings/classic_mail_view.dart';
import '../briefings/email_detail_view.dart';
import '../briefings/sync_banner.dart';
import '../briefings/view_mode.dart';
import '../briefings/view_mode_switcher.dart';
import '../checkin/daily_checkin.dart';
import '../companion/companion_view.dart';
import '../design/tokens.dart';
import '../digest/digest_model.dart';
import '../intent/intent_model.dart';
import '../intent/intent_router.dart';
import '../mail/mail_intelligence.dart';
import '../mail/mail_store.dart';
import '../mail/mail_understanding.dart';
import '../memory/memory_timeline.dart';
import '../memory/resurface_card.dart';
import '../outreach/draft_composer.dart';
import '../outreach/nudge_banner.dart';
import '../outreach/outreach_history.dart';
import '../privacy/privacy_light.dart';
import '../recovery/recovery_setup.dart';
import '../tts/meza_tts.dart';
import '../tts/tts_warning_chip.dart';
import 'failure_banner.dart';
import 'settings_screen.dart';

/// The one top-level shell for the app.
///
/// Meza's brief (`docs/11-ui-ux-brief.md`) calls for **one surface, no
/// tabs**. We keep that: the companion view is the home, and every
/// other screen opens as a bottom-sheet over it. There is no bottom
/// navigation bar; you pull up the actions drawer with a swipe or the
/// top-right icon.
class AppShell extends ConsumerStatefulWidget {
  const AppShell({
    super.key,
    required this.voicePalette,
    this.pendingDrafts = const <Draft>[],
    this.memories = const <TimelineMemory>[],
    this.nudge,
    this.nudgeHandle = '',
    this.resurface,
    this.resurfaceHandle,
    this.checkinPlan,
    this.checkinTimeOfDayPhrase = '',
    this.failure,
    this.privacy = PrivacyLightState.justBetweenUs,
    this.userHandle = '',
    this.onTurnSubmitted,
    this.onTurnRequest,
    this.onFetchDigest,
    this.onFetchBriefing,
    this.onAskBriefing,
    this.onForgetAll,
    this.onDisconnectMail,
    this.onNudgeAccept,
    this.onNudgeDismiss,
    this.onResurfaceLinger,
    this.onResurfaceDismiss,
    this.onApproveDraft,
    this.onDiscardDraft,
    this.onFirstContact,
    this.onCheckinMicOpen,
    this.onDismissFailure,
    this.onRecoverySetupSubmit,
    this.onSummariseRange,
    this.onInvokeSkill,
  });

  final VoicePalette voicePalette;
  final List<Draft> pendingDrafts;
  final List<TimelineMemory> memories;
  final NudgeCandidate? nudge;
  final String nudgeHandle;
  final TimelineMemory? resurface;
  final String? resurfaceHandle;
  final CheckinPlan? checkinPlan;
  final String checkinTimeOfDayPhrase;
  final FailureBannerKind? failure;
  final PrivacyLightState privacy;
  final String userHandle;
  final ValueChanged<String>? onTurnSubmitted;

  /// Called when the STT pipeline emits a recognised intent. The shell
  /// dispatches via [IntentRouter], which shows the right sheet or speaks
  /// the response. Callers supply API-level actions (digest fetch, turn
  /// call, compose creation) via the separate `on*` callbacks below.
  final Future<String?> Function(String text)? onTurnRequest;

  /// If provided, the shell fetches and opens the digest deck when the
  /// user says "news" / "digest". Returns null on failure (shell stays
  /// idle — no crash, just a silent no-op).
  final Future<List<DigestCard>> Function()? onFetchDigest;

  /// Fetch the three Groq-generated flashcard briefings. Returns null
  /// when the backend can't (no access token, Groq unreachable, etc).
  final Future<BriefingSet?> Function()? onFetchBriefing;

  /// Voice dive-in: ask a follow-up on a specific card. Returns the
  /// spoken answer from Groq or null on failure.
  final Future<String?> Function(BriefingCard card, String question)?
      onAskBriefing;

  /// Classic mail view "Summarise unread in range" action. Receives the
  /// window + label ids and returns a briefing scoped to that slice.
  final Future<BriefingSet?> Function({
    required DateTime from,
    required DateTime to,
    required List<String> labelIds,
  })? onSummariseRange;

  /// Voice-dispatched skill invocation. Receives the parsed intent,
  /// typically routes through `GatewayClient.invokeSkill` and narrates
  /// the result. Return value ignored — fire-and-forget.
  final void Function(SkillInvocationIntent intent)? onInvokeSkill;

  final VoidCallback? onForgetAll;
  final VoidCallback? onDisconnectMail;

  /// User wants to draft a message in response to a nudge.
  /// Receives the resolved handle.
  final void Function(NudgeCandidate nudge, String handle)? onNudgeAccept;
  final VoidCallback? onNudgeDismiss;
  final VoidCallback? onResurfaceLinger;
  final VoidCallback? onResurfaceDismiss;

  /// Approve a draft with (possibly edited) body. Shell handles the
  /// first-contact handshake and only calls this on user confirmation.
  final void Function(Draft draft, String body)? onApproveDraft;
  final void Function(Draft draft)? onDiscardDraft;

  /// Async first-contact check. Return true to proceed with the
  /// approve. When null, the shell assumes ack = true — useful for
  /// screenshot tests, never a production default.
  final Future<bool> Function(String handle)? onFirstContact;

  final VoidCallback? onCheckinMicOpen;
  final VoidCallback? onDismissFailure;
  final void Function(RecoverySetupResult)? onRecoverySetupSubmit;

  @override
  ConsumerState<AppShell> createState() => _AppShellState();
}

class _AppShellState extends ConsumerState<AppShell> {
  @override
  void initState() {
    super.initState();
    // Meza greets the user on first entry — she's a talkative character.
    WidgetsBinding.instance.addPostFrameCallback((_) => _greetUser());
  }

  Future<void> _greetUser() async {
    if (!mounted) return;
    final name = widget.userHandle.trim();
    final greeting = name.isEmpty
        ? 'Your command center is ready.'
        : 'Your command center is ready, ${name.split(' ').first}.';
    final tts = ref.read(mezaTtsProvider).valueOrNull;
    await tts?.speak(greeting);
  }

  // ── Intent dispatch ───────────────────────────────────────────────────────

  /// Central intent handler. Called by [CompanionView] on every STT result.
  void _onIntent(MezaIntent intent) {
    final router = IntentRouter(
      context: context,
      speak: (text) async {
        final tts = ref.read(mezaTtsProvider).valueOrNull;
        await tts?.speak(text);
      },
      onNewsDigest: _openDigestDeck,
      onMailBriefing: _openMailBriefing,
      onCompose: (name) => _openComposeFor(name),
      onSearch: _openLocalSearch,
      onSleep: () => debugPrint('sleep intent'),
      onInvokeSkill: widget.onInvokeSkill,
    );
    router.dispatch(intent);
  }

  // ── Feature openers ───────────────────────────────────────────────────────

  void _openDigestDeck() {
    showModalBottomSheet<void>(
      context: context,
      backgroundColor: MezaColors.surfaceVoid,
      isScrollControlled: true,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
      ),
      builder: (_) => FractionallySizedBox(
        heightFactor: 0.92,
        child: _DigestDeckSheet(
          fetchDigest: widget.onFetchDigest,
        ),
      ),
    );
  }

  void _openMailBriefing() {
    // Groq-powered newscaster briefing: 3 flash cards with voice dive-in.
    // Falls back to the legacy digest deck when no briefing callback is
    // wired (e.g. dev builds without GROQ_API_KEY).
    if (widget.onFetchBriefing == null || widget.onAskBriefing == null) {
      _openDigestDeck();
      return;
    }
    showModalBottomSheet<void>(
      context: context,
      backgroundColor: MezaColors.surfaceVoid,
      isScrollControlled: true,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
      ),
      builder: (_) => FractionallySizedBox(
        heightFactor: 0.94,
        child: _BriefingDeckSheet(
          fetchBriefing: widget.onFetchBriefing!,
          onAsk: widget.onAskBriefing!,
          palette: widget.voicePalette,
          onSummariseRange: widget.onSummariseRange,
        ),
      ),
    );
  }

  void _openComposeFor(String? personName) {
    showModalBottomSheet<void>(
      context: context,
      backgroundColor: MezaColors.surfaceVoid,
      isScrollControlled: true,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
      ),
      builder: (sheetCtx) => _QuickComposeSheet(
        initialName: personName ?? '',
        onSend: (name, body) {
          Navigator.of(sheetCtx).pop();
          debugPrint('compose to=$name body=$body');
          // TODO(M4): call widget.onTurnRequest to create + dispatch draft
        },
      ),
    );
  }

  // ignore: unused_element
  void _openSearch(String query) {
    showModalBottomSheet<void>(
      context: context,
      backgroundColor: MezaColors.surfaceVoid,
      isScrollControlled: true,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
      ),
      builder: (_) => FractionallySizedBox(
        heightFactor: 0.8,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _SheetHandle(title: 'search: "$query"'),
            Expanded(
              child: Padding(
                padding: const EdgeInsets.all(24),
                child: Text(
                  'Searching…',
                  style: MezaTypography.bodyLarge.copyWith(
                    color: MezaColors.inkMuted,
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  void _openLocalSearch(String query) {
    showModalBottomSheet<void>(
      context: context,
      backgroundColor: MezaColors.surfaceVoid,
      isScrollControlled: true,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
      ),
      builder: (_) => FractionallySizedBox(
        heightFactor: 0.8,
        child: _SearchSheet(initialQuery: query),
      ),
    );
  }

  void _openVoiceAssistant() {
    showModalBottomSheet<void>(
      context: context,
      backgroundColor: MezaColors.surfaceVoid,
      isScrollControlled: true,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
      ),
      builder: (_) => FractionallySizedBox(
        heightFactor: 0.92,
        child: CompanionView(
          voicePalette: widget.voicePalette,
          initialPrivacy: widget.privacy,
          onTextSubmit: widget.onTurnSubmitted,
          onIntent: _onIntent,
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      body: SafeArea(
        bottom: false,
        child: Column(
          children: [
            // Sync status banner — shows offline state or stale sync.
            const _SyncStatusBanner(),
            Padding(
              padding: const EdgeInsets.fromLTRB(20, 8, 20, 0),
              child: _buildTopStack(),
            ),
            // Main interactive surface — companion view + overlaid chrome.
            Expanded(
              child: Stack(
                children: [
                  // Base: companion view (avatar + captions + privacy light).
                  Positioned.fill(
                    child: _CommandCenterHome(
                      userHandle: widget.userHandle,
                      privacy: widget.privacy,
                      pendingDraftCount: widget.pendingDrafts.length,
                      onOpenBriefing: _openMailBriefing,
                      onOpenDigest: _openDigestDeck,
                      onOpenVoice: _openVoiceAssistant,
                      onOpenCompose: () => _openComposeFor(null),
                      onOpenActionQueue: _openActionQueue,
                      onSearch: _openLocalSearch,
                      onAsk: widget.onTurnSubmitted,
                      onOpenMemoryTimeline: _openMemoryTimeline,
                      onOpenOutreachHistory: _openOutreachHistory,
                      onOpenAutonomyLedger: _openAutonomyLedger,
                      onOpenSettings: _openSettings,
                    ),
                  ),

                  // Failure banner at the bottom. Warm copy, dismissible.
                  if (widget.failure != null)
                    Positioned(
                      left: 20,
                      right: 20,
                      bottom: 24,
                      child: FailureBanner(
                        kind: widget.failure!,
                        onDismiss: widget.onDismissFailure ?? () {},
                      ),
                    ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildTopStack() {
    final checkin = widget.checkinPlan == null
        ? null
        : DailyCheckin(
            plan: widget.checkinPlan!,
            handle: widget.userHandle,
            timeOfDayPhrase: widget.checkinTimeOfDayPhrase,
            nudgePhrase: _renderNudge(widget.nudge, widget.nudgeHandle),
            onMicOpen: widget.onCheckinMicOpen ?? () {},
          );
    final nudge = widget.nudge == null
        ? null
        : NudgeBanner(
            nudge: widget.nudge!,
            handle: widget.nudgeHandle,
            onDraft: () =>
                widget.onNudgeAccept?.call(widget.nudge!, widget.nudgeHandle),
            onDismiss: widget.onNudgeDismiss ?? () {},
          );
    final resurface = widget.resurface == null
        ? null
        : ResurfaceCard(
            memoryPlaintext: widget.resurface!.bodyPlaintext,
            handle: widget.resurfaceHandle,
            onLinger: widget.onResurfaceLinger ?? () {},
            onDismiss: widget.onResurfaceDismiss ?? () {},
          );
    if (checkin == null && nudge == null && resurface == null) {
      return const SizedBox.shrink();
    }
    return _TopStack(checkin: checkin, nudge: nudge, resurface: resurface);
  }

  String _renderNudge(NudgeCandidate? n, String h) {
    if (n == null) return '';
    return switch (n.copy) {
      'thinking_of' => 'thinking of $h?',
      'want_to_tell' => 'want to tell $h something?',
      'on_my_mind_too' => "$h's been on my mind too.",
      _ => 'want to say hi to $h?',
    };
  }

  void _openMemoryTimeline() {
    showModalBottomSheet<void>(
      context: context,
      backgroundColor: MezaColors.surfaceVoid,
      isScrollControlled: true,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
      ),
      builder: (_) => FractionallySizedBox(
        heightFactor: 0.9,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            const _SheetHandle(title: 'memories'),
            Expanded(child: MemoryTimeline(memories: widget.memories)),
          ],
        ),
      ),
    );
  }

  void _openOutreachHistory() {
    showModalBottomSheet<void>(
      context: context,
      backgroundColor: MezaColors.surfaceVoid,
      isScrollControlled: true,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
      ),
      builder: (sheetCtx) => FractionallySizedBox(
        heightFactor: 0.9,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            const _SheetHandle(title: 'outreach'),
            Expanded(
              child: OutreachHistory(
                drafts: widget.pendingDrafts,
                handleFor: (personId) => personId, // client resolves locally
                onTapDraft: widget.pendingDrafts.isEmpty
                    ? null
                    : (d) {
                        Navigator.of(sheetCtx).pop();
                        _openDraftComposer(d);
                      },
              ),
            ),
          ],
        ),
      ),
    );
  }

  void _openAutonomyLedger() {
    showModalBottomSheet<void>(
      context: context,
      backgroundColor: MezaColors.surfaceVoid,
      isScrollControlled: true,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
      ),
      builder: (_) => FractionallySizedBox(
        heightFactor: 0.9,
        child: Consumer(
          builder: (context, ref, _) =>
              FutureBuilder<List<AutonomousActionEntry>>(
            future: _loadAutonomyLedger(ref),
            builder: (context, snap) {
              if (snap.connectionState != ConnectionState.done) {
                return const Center(
                  child: CircularProgressIndicator(
                    color: MezaColors.accentEmerald,
                    strokeWidth: 2,
                  ),
                );
              }
              return AutonomousAuditView(
                entries: snap.data ?? const <AutonomousActionEntry>[],
                onUndo: (entry) async {
                  final client = ref.read(gatewayClientProvider);
                  final userId = ref.read(currentUserIdProvider);
                  await client.autonomousUndo(
                    userId: userId,
                    actionId: entry.id,
                  );
                },
                onFeedback: (entry, state) async {
                  final client = ref.read(gatewayClientProvider);
                  final userId = ref.read(currentUserIdProvider);
                  final ok = await client.autonomousFeedback(
                    userId: userId,
                    actionId: entry.id,
                    feedbackState: state,
                  );
                  if (!ok) throw StateError('feedback was not recorded');
                },
              );
            },
          ),
        ),
      ),
    );
  }

  Future<List<AutonomousActionEntry>> _loadAutonomyLedger(WidgetRef ref) async {
    try {
      final client = ref.read(gatewayClientProvider);
      final userId = ref.read(currentUserIdProvider);
      final rows = await client.autonomousLog(userId: userId);
      return rows.map(_autonomousEntryFromGateway).toList(growable: false);
    } catch (e) {
      debugPrint('autonomy ledger load failed: $e');
      return const <AutonomousActionEntry>[];
    }
  }

  AutonomousActionEntry _autonomousEntryFromGateway(
    GatewayAutonomousAction action,
  ) {
    return AutonomousActionEntry(
      id: action.id,
      kind: action.kind,
      mailId: action.mailId,
      executedAt: action.executedAt,
      undoableUntil: action.undoAvailable
          ? action.undoableUntil
          : DateTime.fromMillisecondsSinceEpoch(0),
      summary: _autonomousSummary(action),
      triggerSource: action.triggerSource,
      risk: action.risk,
      confidence: action.confidence,
      providerRequestId: action.providerRequestId,
      undoAvailable: action.undoAvailable,
      feedbackState: action.feedbackState,
    );
  }

  String _autonomousSummary(GatewayAutonomousAction action) {
    final target = action.mailId == null ? '' : ' for ${action.mailId}';
    return switch (action.kind) {
      'label_intent' => 'Labeled mail intent$target',
      'archive_cold_bulk' => 'Archived low-risk bulk mail$target',
      'auto_unsubscribe_dismissed' =>
        'Unsubscribed from dismissed sender$target',
      _ => 'Logged ${action.kind.replaceAll('_', ' ')}$target',
    };
  }

  void _openActionQueue() {
    showModalBottomSheet<void>(
      context: context,
      backgroundColor: MezaColors.surfaceVoid,
      isScrollControlled: true,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
      ),
      builder: (sheetCtx) => FractionallySizedBox(
        heightFactor: 0.9,
        child: _ActionQueueSheet(
          drafts: widget.pendingDrafts,
          onTapDraft: (draft) {
            Navigator.of(sheetCtx).pop();
            _openDraftComposer(draft);
          },
        ),
      ),
    );
  }

  Future<void> _openDraftComposer(Draft d) async {
    await showModalBottomSheet<void>(
      context: context,
      backgroundColor: MezaColors.surfaceVoid,
      isScrollControlled: true,
      builder: (sheetCtx) => DraftComposer(
        draft: d,
        handle: d.personId, // client resolves locally; handle comes from app
        onApprove: (body) async {
          Navigator.of(sheetCtx).pop();
          final ack = d.firstContact
              ? await (widget.onFirstContact?.call(d.personId) ??
                  Future<bool>.value(true))
              : true;
          if (!ack) return;
          widget.onApproveDraft?.call(d, body);
        },
        onDiscard: () {
          Navigator.of(sheetCtx).pop();
          widget.onDiscardDraft?.call(d);
        },
      ),
    );
  }

  void _openSettings() {
    Navigator.of(context).push(MaterialPageRoute<void>(
      builder: (_) => SettingsScreen(
        onForgetAll: widget.onForgetAll,
        onDisconnectMail: widget.onDisconnectMail,
        onRecoverySetupSubmit: widget.onRecoverySetupSubmit,
        ttsVolume: ref.read(mezaTtsVolumeProvider),
        onTtsVolumeChanged: (value) =>
            ref.read(mezaTtsVolumeProvider.notifier).setVolume(value),
      ),
    ));
  }
}

// Small internal widgets ---------------------------------------------------

class _CommandCenterHome extends ConsumerWidget {
  const _CommandCenterHome({
    required this.userHandle,
    required this.privacy,
    required this.pendingDraftCount,
    required this.onOpenBriefing,
    required this.onOpenDigest,
    required this.onOpenVoice,
    required this.onOpenCompose,
    required this.onOpenActionQueue,
    required this.onSearch,
    required this.onAsk,
    required this.onOpenMemoryTimeline,
    required this.onOpenOutreachHistory,
    required this.onOpenAutonomyLedger,
    required this.onOpenSettings,
  });

  final String userHandle;
  final PrivacyLightState privacy;
  final int pendingDraftCount;
  final VoidCallback onOpenBriefing;
  final VoidCallback onOpenDigest;
  final VoidCallback onOpenVoice;
  final VoidCallback onOpenCompose;
  final VoidCallback onOpenActionQueue;
  final ValueChanged<String> onSearch;
  final ValueChanged<String>? onAsk;
  final VoidCallback onOpenMemoryTimeline;
  final VoidCallback onOpenOutreachHistory;
  final VoidCallback onOpenAutonomyLedger;
  final VoidCallback onOpenSettings;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final storeAsync = ref.watch(mailStoreProvider);
    return storeAsync.when(
      data: (store) => FutureBuilder<_CommandCenterSnapshot>(
        future: _CommandCenterSnapshot.load(store),
        builder: (context, snap) {
          final data = snap.data ?? _CommandCenterSnapshot.empty();
          return _CommandCenterBody(
            snapshot: data,
            userHandle: userHandle,
            privacy: privacy,
            pendingDraftCount: pendingDraftCount,
            loading: snap.connectionState == ConnectionState.waiting,
            onOpenBriefing: onOpenBriefing,
            onOpenDigest: onOpenDigest,
            onOpenVoice: onOpenVoice,
            onOpenCompose: onOpenCompose,
            onOpenActionQueue: onOpenActionQueue,
            onSearch: onSearch,
            onAsk: onAsk,
            onOpenMemoryTimeline: onOpenMemoryTimeline,
            onOpenOutreachHistory: onOpenOutreachHistory,
            onOpenAutonomyLedger: onOpenAutonomyLedger,
            onOpenSettings: onOpenSettings,
          );
        },
      ),
      loading: () => _CommandCenterBody(
        snapshot: _CommandCenterSnapshot.empty(),
        userHandle: userHandle,
        privacy: privacy,
        pendingDraftCount: pendingDraftCount,
        loading: true,
        onOpenBriefing: onOpenBriefing,
        onOpenDigest: onOpenDigest,
        onOpenVoice: onOpenVoice,
        onOpenCompose: onOpenCompose,
        onOpenActionQueue: onOpenActionQueue,
        onSearch: onSearch,
        onAsk: onAsk,
        onOpenMemoryTimeline: onOpenMemoryTimeline,
        onOpenOutreachHistory: onOpenOutreachHistory,
        onOpenAutonomyLedger: onOpenAutonomyLedger,
        onOpenSettings: onOpenSettings,
      ),
      error: (_, __) => _CommandCenterBody(
        snapshot: _CommandCenterSnapshot.empty(),
        userHandle: userHandle,
        privacy: privacy,
        pendingDraftCount: pendingDraftCount,
        loading: false,
        onOpenBriefing: onOpenBriefing,
        onOpenDigest: onOpenDigest,
        onOpenVoice: onOpenVoice,
        onOpenCompose: onOpenCompose,
        onOpenActionQueue: onOpenActionQueue,
        onSearch: onSearch,
        onAsk: onAsk,
        onOpenMemoryTimeline: onOpenMemoryTimeline,
        onOpenOutreachHistory: onOpenOutreachHistory,
        onOpenAutonomyLedger: onOpenAutonomyLedger,
        onOpenSettings: onOpenSettings,
      ),
    );
  }
}

class _CommandCenterBody extends ConsumerStatefulWidget {
  const _CommandCenterBody({
    required this.snapshot,
    required this.userHandle,
    required this.privacy,
    required this.pendingDraftCount,
    required this.loading,
    required this.onOpenBriefing,
    required this.onOpenDigest,
    required this.onOpenVoice,
    required this.onOpenCompose,
    required this.onOpenActionQueue,
    required this.onSearch,
    required this.onAsk,
    required this.onOpenMemoryTimeline,
    required this.onOpenOutreachHistory,
    required this.onOpenAutonomyLedger,
    required this.onOpenSettings,
  });

  final _CommandCenterSnapshot snapshot;
  final String userHandle;
  final PrivacyLightState privacy;
  final int pendingDraftCount;
  final bool loading;
  final VoidCallback onOpenBriefing;
  final VoidCallback onOpenDigest;
  final VoidCallback onOpenVoice;
  final VoidCallback onOpenCompose;
  final VoidCallback onOpenActionQueue;
  final ValueChanged<String> onSearch;
  final ValueChanged<String>? onAsk;
  final VoidCallback onOpenMemoryTimeline;
  final VoidCallback onOpenOutreachHistory;
  final VoidCallback onOpenAutonomyLedger;
  final VoidCallback onOpenSettings;

  @override
  ConsumerState<_CommandCenterBody> createState() => _CommandCenterBodyState();
}

class _CommandCenterBodyState extends ConsumerState<_CommandCenterBody> {
  final _askCtrl = TextEditingController();
  bool _clearingBulk = false;

  @override
  void dispose() {
    _askCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final firstName = widget.userHandle.trim().split(' ').first;
    final greeting =
        firstName.isEmpty ? 'Command center' : '$firstName command center';

    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(20, 20, 20, 32),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    PrivacyLight(
                      state: widget.privacy,
                      onTap: () => showModalBottomSheet<void>(
                        context: context,
                        backgroundColor: Colors.transparent,
                        builder: (_) => PrivacyDetail(state: widget.privacy),
                      ),
                    ),
                    const SizedBox(height: 18),
                    Text(
                      greeting,
                      style: MezaTypography.displaySmall.copyWith(
                        color: MezaColors.inkPrimary,
                        letterSpacing: 0,
                      ),
                    ),
                    const SizedBox(height: 6),
                    Text(
                      widget.snapshot.statusLine,
                      style: MezaTypography.bodyMedium.copyWith(
                        color: MezaColors.inkMuted,
                      ),
                    ),
                  ],
                ),
              ),
              IconButton(
                tooltip: 'voice assistant',
                onPressed: widget.onOpenVoice,
                icon: const Icon(Icons.mic_rounded),
                color: MezaColors.accentEmerald,
              ),
            ],
          ),
          const SizedBox(height: 12),
          Align(
            alignment: Alignment.centerRight,
            child: Wrap(
              spacing: 8,
              runSpacing: 8,
              alignment: WrapAlignment.end,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                const TtsWarningChip(),
                _CircleAction(
                  icon: Icons.history,
                  tooltip: 'memories',
                  onTap: widget.onOpenMemoryTimeline,
                ),
                _CircleAction(
                  icon: Icons.outbox_outlined,
                  tooltip: 'outreach',
                  onTap: widget.onOpenOutreachHistory,
                ),
                _CircleAction(
                  icon: Icons.receipt_long_outlined,
                  tooltip: 'autonomy ledger',
                  onTap: widget.onOpenAutonomyLedger,
                ),
                _CircleAction(
                  icon: Icons.settings_outlined,
                  tooltip: 'settings',
                  onTap: widget.onOpenSettings,
                ),
              ],
            ),
          ),
          const SizedBox(height: 22),
          Wrap(
            spacing: 10,
            runSpacing: 10,
            children: [
              _CommandActionButton(
                icon: Icons.dashboard_customize_rounded,
                label: 'Briefing',
                onTap: widget.onOpenBriefing,
              ),
              _CommandActionButton(
                icon: Icons.search_rounded,
                label: 'Search',
                onTap: () => widget.onSearch(''),
              ),
              _CommandActionButton(
                icon: Icons.edit_note_rounded,
                label: 'Compose',
                onTap: widget.onOpenCompose,
              ),
              _CommandActionButton(
                icon: Icons.newspaper_rounded,
                label: 'Digest',
                onTap: widget.onOpenDigest,
              ),
            ],
          ),
          const SizedBox(height: 18),
          _AskBox(
            controller: _askCtrl,
            onSubmit: (text) {
              final trimmed = text.trim();
              if (trimmed.isEmpty) return;
              widget.onAsk?.call(trimmed);
              _askCtrl.clear();
            },
          ),
          if (widget.snapshot.accounts.isNotEmpty) ...[
            const SizedBox(height: 14),
            _SyncCapabilityStrip(snapshot: widget.snapshot),
          ],
          const SizedBox(height: 18),
          LayoutBuilder(
            builder: (context, constraints) {
              final compact = constraints.maxWidth < 720;
              final tiles = [
                _MetricTile(
                  label: 'needs me',
                  value: widget.snapshot.needsMe.toString(),
                  icon: Icons.priority_high_rounded,
                ),
                _MetricTile(
                  label: 'can clear',
                  value: widget.snapshot.canClear.toString(),
                  icon: Icons.auto_delete_outlined,
                ),
                _MetricTile(
                  label: 'relationships',
                  value: widget.snapshot.relationships.length.toString(),
                  icon: Icons.people_alt_outlined,
                ),
                _MetricTile(
                  label: 'action queue',
                  value: (widget.pendingDraftCount +
                          widget.snapshot.pendingOutboundCount +
                          widget.snapshot.openTaskCount)
                      .toString(),
                  icon: Icons.fact_check_outlined,
                  onTap: widget.onOpenActionQueue,
                ),
              ];
              return GridView.count(
                crossAxisCount: compact ? 2 : 4,
                mainAxisSpacing: 10,
                crossAxisSpacing: 10,
                childAspectRatio: compact ? 1.8 : 1.55,
                physics: const NeverScrollableScrollPhysics(),
                shrinkWrap: true,
                children: tiles,
              );
            },
          ),
          const SizedBox(height: 20),
          if (widget.loading)
            const Center(
              child: Padding(
                padding: EdgeInsets.all(24),
                child: CircularProgressIndicator(
                  color: MezaColors.accentEmerald,
                  strokeWidth: 2,
                ),
              ),
            )
          else ...[
            if (widget.snapshot.projects.isNotEmpty) ...[
              _SectionHeader(
                title: 'Active projects',
                action: 'search',
                onAction: () => widget.onSearch(''),
              ),
              const SizedBox(height: 8),
              ...widget.snapshot.projects.take(3).map(
                    (p) => _ProjectSignalTile(
                      project: p,
                      onTap: () => _openProjectMail(p),
                    ),
                  ),
              const SizedBox(height: 20),
            ],
            if (widget.snapshot.commitments.isNotEmpty) ...[
              _SectionHeader(
                title: 'Commitments and decisions',
                action: 'review',
                onAction: widget.onOpenActionQueue,
              ),
              const SizedBox(height: 8),
              ...widget.snapshot.commitments.take(4).map(
                    (s) => _InsightSignalTile(
                      signal: s,
                      onTap: () => Navigator.of(context).push(
                        MaterialPageRoute<void>(
                          builder: (_) => EmailDetailView(envelope: s.envelope),
                        ),
                      ),
                    ),
                  ),
              const SizedBox(height: 20),
            ],
            if (widget.snapshot.opportunities.isNotEmpty) ...[
              _SectionHeader(
                title: 'Opportunities',
                action: 'review',
                onAction: widget.onOpenBriefing,
              ),
              const SizedBox(height: 8),
              ...widget.snapshot.opportunities.take(3).map(
                    (s) => _InsightSignalTile(
                      signal: s,
                      onTap: () => Navigator.of(context).push(
                        MaterialPageRoute<void>(
                          builder: (_) => EmailDetailView(envelope: s.envelope),
                        ),
                      ),
                    ),
                  ),
              const SizedBox(height: 20),
            ],
            _SectionHeader(
              title: 'Who needs you',
              action: 'open briefing',
              onAction: widget.onOpenBriefing,
            ),
            const SizedBox(height: 8),
            if (widget.snapshot.waiting.isEmpty)
              _EmptyCommandMessage(
                text: widget.snapshot.firstSyncPending
                    ? 'Mail is connected and the first sync is still warming up. This list will fill as recent threads arrive.'
                    : widget.snapshot.syncHasFailed
                        ? 'The last mail sync needs attention. Your cached mail stays available while Meza retries.'
                        : 'No urgent cached threads right now.',
              )
            else
              ...widget.snapshot.waiting.take(5).map(
                    (m) => _ThreadSignalTile(
                      envelope: m,
                      onTap: () => Navigator.of(context).push(
                        MaterialPageRoute<void>(
                          builder: (_) => EmailDetailView(envelope: m),
                        ),
                      ),
                    ),
                  ),
            if (widget.snapshot.safeClears.isNotEmpty) ...[
              const SizedBox(height: 20),
              _SectionHeader(
                title: 'Can be cleared',
                action: _clearingBulk ? 'working...' : 'mark all read',
                onAction: _clearingBulk
                    ? null
                    : () => _markSafeClearsRead(widget.snapshot.safeClears),
              ),
              const SizedBox(height: 8),
              _BulkClearToolbar(
                busy: _clearingBulk,
                count: widget.snapshot.canClear,
                onMarkRead: () =>
                    _markSafeClearsRead(widget.snapshot.safeClears),
                onArchive: () => _archiveSafeClears(widget.snapshot.safeClears),
                onReview: () => widget.onSearch('unsubscribe'),
              ),
              const SizedBox(height: 8),
              ...widget.snapshot.safeClears.take(3).map(
                    (s) => _InsightSignalTile(
                      signal: s,
                      onTap: () => Navigator.of(context).push(
                        MaterialPageRoute<void>(
                          builder: (_) => EmailDetailView(envelope: s.envelope),
                        ),
                      ),
                    ),
                  ),
            ],
            const SizedBox(height: 20),
            _SectionHeader(
              title: 'Relationship context',
              action: 'search people',
              onAction: () => widget.onSearch(''),
            ),
            const SizedBox(height: 8),
            if (widget.snapshot.relationships.isEmpty)
              _EmptyCommandMessage(
                text: widget.snapshot.firstSyncPending
                    ? 'People and organization context appears as soon as enough messages are indexed.'
                    : 'Relationship signals will appear as conversations accumulate.',
              )
            else
              ...widget.snapshot.relationships.take(6).map(
                    (r) => _RelationshipSignalTile(
                      signal: r,
                      onTap: () => _openRelationshipProfile(context, r),
                    ),
                  ),
          ],
        ],
      ),
    );
  }

  void _openRelationshipProfile(
    BuildContext context,
    _RelationshipSignal signal,
  ) {
    showModalBottomSheet<void>(
      context: context,
      backgroundColor: MezaColors.surfaceVoid,
      isScrollControlled: true,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
      ),
      builder: (_) => FractionallySizedBox(
        heightFactor: 0.72,
        child: _RelationshipProfileSheet(signal: signal),
      ),
    );
  }

  void _openProjectMail(_ProjectSignal project) {
    final citations = project.citations;
    if (citations.isEmpty) {
      widget.onSearch(project.label);
      return;
    }
    if (citations.length == 1) {
      Navigator.of(context).push(
        MaterialPageRoute<void>(
          builder: (_) => EmailDetailView(envelope: citations.first),
        ),
      );
      return;
    }

    showModalBottomSheet<void>(
      context: context,
      backgroundColor: MezaColors.surfaceVoid,
      isScrollControlled: true,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
      ),
      builder: (sheetContext) => FractionallySizedBox(
        heightFactor: 0.72,
        child: _ProjectMailSheet(
          project: project,
          onOpen: (envelope) {
            Navigator.of(sheetContext).pop();
            Navigator.of(context).push(
              MaterialPageRoute<void>(
                builder: (_) => EmailDetailView(envelope: envelope),
              ),
            );
          },
        ),
      ),
    );
  }

  Future<void> _markSafeClearsRead(List<_InsightSignal> signals) async {
    await _applySafeClearBatch(
      signals,
      label: 'Marked clearable mail as read',
      apply: (store, env, now) async {
        if (!env.unread) return false;
        await store.markRead(messageId: env.id, read: true, nowMs: now);
        return true;
      },
    );
  }

  Future<void> _archiveSafeClears(List<_InsightSignal> signals) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        backgroundColor: MezaColors.surfaceRaised,
        title: const Text('Archive clearable mail?'),
        content: Text(
          'This moves the clearable bulk/list threads out of your inbox. It is queued safely and can still be found in mail search.',
          style: MezaTypography.bodyMedium.copyWith(
            color: MezaColors.inkMuted,
            height: 1.35,
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(context).pop(false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(context).pop(true),
            child: const Text('Archive'),
          ),
        ],
      ),
    );
    if (ok != true) return;
    await _applySafeClearBatch(
      signals,
      label: 'Archived clearable mail',
      apply: (store, env, now) async {
        await store.archive(messageId: env.id, nowMs: now);
        return true;
      },
    );
  }

  Future<void> _applySafeClearBatch(
    List<_InsightSignal> signals, {
    required String label,
    required Future<bool> Function(MailStore, MessageEnvelope, int) apply,
  }) async {
    if (_clearingBulk || signals.isEmpty) return;
    final store = ref.read(mailStoreProvider).asData?.value;
    if (store == null) return;
    setState(() => _clearingBulk = true);
    var changed = 0;
    try {
      final now = DateTime.now().millisecondsSinceEpoch;
      final clearable = await store.classifiedMessages(
        actionState: 'can_clear',
        limit: 10000,
      );
      final targets = clearable.isEmpty
          ? signals.map((s) => s.envelope).toList(growable: false)
          : clearable.map((c) => c.envelope).toList(growable: false);
      final seen = <String>{};
      for (final env in targets) {
        if (!seen.add(env.id)) continue;
        if (await apply(store, env, now)) changed++;
      }
      final engine = await ref.read(mailSyncEngineProvider.future);
      for (final accountId in targets
          .map((env) => env.accountId)
          .where((id) => id.trim().isNotEmpty)
          .toSet()) {
        unawaited(engine.sync(accountId));
      }
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('$label ($changed)')),
      );
    } catch (e) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('Could not clear mail: $e')),
      );
    } finally {
      if (mounted) setState(() => _clearingBulk = false);
    }
  }
}

class _BulkClearToolbar extends StatelessWidget {
  const _BulkClearToolbar({
    required this.busy,
    required this.count,
    required this.onMarkRead,
    required this.onArchive,
    required this.onReview,
  });

  final bool busy;
  final int count;
  final VoidCallback onMarkRead;
  final VoidCallback onArchive;
  final VoidCallback onReview;

  @override
  Widget build(BuildContext context) {
    return Wrap(
      spacing: 8,
      runSpacing: 8,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        Text(
          '$count clearable',
          style: MezaTypography.labelSmall.copyWith(
            color: MezaColors.inkMuted,
            fontWeight: FontWeight.w700,
          ),
        ),
        _MiniActionChip(
          icon: Icons.mark_email_read_outlined,
          label: 'Mark read',
          onTap: busy ? null : onMarkRead,
        ),
        _MiniActionChip(
          icon: Icons.archive_outlined,
          label: 'Archive',
          onTap: busy ? null : onArchive,
        ),
        _MiniActionChip(
          icon: Icons.search_rounded,
          label: 'Review',
          onTap: busy ? null : onReview,
        ),
      ],
    );
  }
}

class _MiniActionChip extends StatelessWidget {
  const _MiniActionChip({
    required this.icon,
    required this.label,
    required this.onTap,
  });

  final IconData icon;
  final String label;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    return InkWell(
      borderRadius: BorderRadius.circular(999),
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 7),
        decoration: BoxDecoration(
          color: MezaColors.surfaceRaised,
          borderRadius: BorderRadius.circular(999),
          border: Border.all(
            color: MezaColors.inkSubtle.withValues(alpha: 0.16),
          ),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(icon, size: 14, color: MezaColors.accentEmerald),
            const SizedBox(width: 6),
            Text(
              label,
              style: MezaTypography.labelSmall.copyWith(
                color: MezaColors.inkPrimary,
                fontWeight: FontWeight.w700,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _CommandCenterSnapshot {
  const _CommandCenterSnapshot({
    required this.accounts,
    required this.waiting,
    required this.openLoops,
    required this.safeClears,
    required this.commitments,
    required this.opportunities,
    required this.projects,
    required this.relationships,
    required this.needsMe,
    required this.canClear,
    required this.pendingOutboundCount,
    required this.openTaskCount,
    required this.totalMessages,
    required this.lastPulledAtMs,
    required this.syncFailureStreak,
  });

  final List<MailAccount> accounts;
  final List<MessageEnvelope> waiting;
  final List<_InsightSignal> openLoops;
  final List<_InsightSignal> safeClears;
  final List<_InsightSignal> commitments;
  final List<_InsightSignal> opportunities;
  final List<_ProjectSignal> projects;
  final List<_RelationshipSignal> relationships;
  final int needsMe;
  final int canClear;
  final int pendingOutboundCount;
  final int openTaskCount;
  final int totalMessages;
  final int lastPulledAtMs;
  final int syncFailureStreak;

  bool get firstSyncPending =>
      accounts.isNotEmpty && totalMessages == 0 && syncFailureStreak == 0;

  bool get syncHasFailed => syncFailureStreak > 0;

  String get statusLine {
    if (accounts.isEmpty) {
      return 'Connect mail to build your private relationship map.';
    }
    if (firstSyncPending) {
      return 'Mail is connected. First sync is reading recent threads now.';
    }
    if (syncHasFailed) {
      return 'Mail is connected, but the last sync needs attention.';
    }
    if (lastPulledAtMs > 0) {
      return 'Email, relationships, open loops and actions are up to date.';
    }
    return 'Email, relationships, open loops and actions in one place.';
  }

  static _CommandCenterSnapshot empty() => const _CommandCenterSnapshot(
        accounts: [],
        waiting: [],
        openLoops: [],
        safeClears: [],
        commitments: [],
        opportunities: [],
        projects: [],
        relationships: [],
        needsMe: 0,
        canClear: 0,
        pendingOutboundCount: 0,
        openTaskCount: 0,
        totalMessages: 0,
        lastPulledAtMs: 0,
        syncFailureStreak: 0,
      );

  static Future<_CommandCenterSnapshot> load(MailStore store) async {
    final accounts = await store.listAccounts();
    final pendingOutbound = await store.pendingOutbound();
    final failedOutbound = await store.failedOutbound();
    final openTasks = await store.openMailTasks(limit: 200);
    final messages = <MessageEnvelope>[];
    var lastPulledAtMs = 0;
    var syncFailureStreak = 0;
    for (final account in accounts) {
      messages.addAll(await store.listRecentMessages(
        accountId: account.id,
        limit: 220,
        includeOutbound: true,
      ));
      final cursor = await store.syncCursor(account.id);
      if (cursor != null) {
        if (cursor.lastPulledAtMs > lastPulledAtMs) {
          lastPulledAtMs = cursor.lastPulledAtMs;
        }
        syncFailureStreak += cursor.failureStreak;
      }
    }
    messages.sort((a, b) => b.sentAtMs.compareTo(a.sentAtMs));
    await store.ensureIntelligenceForMessages(messages);
    final needsClassified = await store.classifiedMessages(
      needsUserOnly: true,
      limit: 12,
    );
    final clearClassified = await store.classifiedMessages(
      actionState: 'can_clear',
      limit: 120,
    );
    final canonicalClassified = await store.classifiedMessages(limit: 120);
    final waiting =
        needsClassified.map((m) => m.envelope).toList(growable: false);
    final openLoops = needsClassified
        .take(8)
        .map(_classifiedOpenLoopSignal)
        .toList(growable: false);
    final safeClears =
        clearClassified.map(_classifiedSafeClearSignal).toList(growable: false);
    final commitments = canonicalClassified
        .where((m) =>
            m.threadState?.openLoopOwner == 'user' ||
            m.threadState?.openLoopOwner == 'other_party')
        .take(8)
        .map(_classifiedCommitmentSignal)
        .toList(growable: false);
    final opportunities = canonicalClassified
        .where((m) =>
            m.classification.category == 'career' &&
            m.classification.actionState != 'can_clear' &&
            m.senderIdentity?.identityKind != 'newsletter' &&
            m.senderIdentity?.identityKind != 'service')
        .take(6)
        .map(_classifiedOpportunitySignal)
        .toList(growable: false);
    final projectClusters = await store.listActiveProjectClusters(limit: 6);
    final projects = <_ProjectSignal>[];
    for (final cluster in projectClusters) {
      final ids = cluster.citations
          .map((c) => c['message_id']?.toString() ?? '')
          .where((id) => id.isNotEmpty)
          .toSet()
          .toList(growable: false);
      final citations = await store.findByIds(ids);
      projects.add(_ProjectSignal(
        label: cluster.label,
        count: cluster.messageCount,
        lastSeenMs: cluster.lastSeenMs,
        participants: cluster.participants,
        citations: citations,
      ));
    }
    final canClear =
        await store.countClassifiedMessages(actionState: 'can_clear');
    final needsMe = await store.countClassifiedMessages(needsUserOnly: true);
    final tasksBySender = <String, int>{};
    for (final task in openTasks) {
      final key = task.sourceFrom.trim().toLowerCase();
      if (key.isEmpty) continue;
      tasksBySender[key] = (tasksBySender[key] ?? 0) + 1;
    }
    final relationshipProfiles =
        await store.listRelationshipProfiles(limit: 12);
    final relationships = <_RelationshipSignal>[];
    for (final profile in relationshipProfiles) {
      final recent = await store.messagesForAddress(profile.email, limit: 8);
      relationships.add(_RelationshipSignal(
        label: profile.label,
        email: profile.email,
        personId:
            profile.entityId.startsWith('person:') ? null : profile.entityId,
        count: profile.messageCount,
        lastSeenMs: profile.lastSeenMs,
        openCount: profile.openCount,
        taskCount: tasksBySender[profile.email.toLowerCase()] ?? 0,
        recent: recent,
        projectLabels: projects
            .where((p) => p.participants.contains(profile.label))
            .map((p) => p.label)
            .take(4)
            .toList(growable: false),
      ));
    }
    return _CommandCenterSnapshot(
      accounts: accounts,
      waiting: waiting,
      openLoops: openLoops,
      safeClears: safeClears,
      commitments: commitments,
      opportunities: opportunities,
      projects: projects,
      relationships: relationships,
      needsMe: needsMe,
      canClear: canClear,
      pendingOutboundCount: pendingOutbound.length + failedOutbound.length,
      openTaskCount: openTasks.length,
      totalMessages: messages.length,
      lastPulledAtMs: lastPulledAtMs,
      syncFailureStreak: syncFailureStreak,
    );
  }

  static String _senderLabel(MessageEnvelope m) {
    final display = m.resolvedDisplayName ?? m.fromDisplay;
    if (display != null && display.trim().isNotEmpty) return display.trim();
    if (m.fromAddress.contains('@')) return m.fromAddress.split('@').first;
    return m.fromAddress.isEmpty ? 'Unknown sender' : m.fromAddress;
  }

  static _InsightSignal _classifiedOpenLoopSignal(
    ClassifiedMessage<MessageEnvelope> item,
  ) {
    final m = item.envelope;
    final request = item.threadState?.requestType ?? 'reply';
    final evidence = item.threadState?.evidence.join('; ') ??
        item.classification.evidence.join('; ');
    return _InsightSignal(
      title: '${_senderLabel(m)} needs your $request',
      body: _subjectOrPreview(m),
      why:
          '${evidence.isEmpty ? 'Cited thread-state evidence' : evidence}. Confidence ${(item.classification.confidence * 100).round()}%.',
      citation: _citation(m),
      envelope: m,
      icon: Icons.mark_email_unread_outlined,
    );
  }

  static _InsightSignal _classifiedSafeClearSignal(
    ClassifiedMessage<MessageEnvelope> item,
  ) {
    final m = item.envelope;
    final reason = item.classification.evidence.join('; ');
    return _InsightSignal(
      title: 'Clear ${_senderLabel(m)}',
      body: _subjectOrPreview(m),
      why: reason.isEmpty
          ? 'Canonical classifier marked this as safe to review and clear.'
          : reason,
      citation: _citation(m),
      envelope: m,
      icon: Icons.auto_delete_outlined,
    );
  }

  static _InsightSignal _classifiedCommitmentSignal(
    ClassifiedMessage<MessageEnvelope> item,
  ) {
    final m = item.envelope;
    final owner = item.threadState?.openLoopOwner == 'other_party'
        ? 'Waiting on them'
        : 'Needs you';
    return _InsightSignal(
      title: owner,
      body: _subjectOrPreview(m),
      why: item.classification.evidence.join('; '),
      citation: _citation(m),
      envelope: m,
      icon: Icons.pending_actions_rounded,
    );
  }

  static _InsightSignal _classifiedOpportunitySignal(
    ClassifiedMessage<MessageEnvelope> item,
  ) {
    final m = item.envelope;
    return _InsightSignal(
      title: 'Career context from ${_senderLabel(m)}',
      body: _subjectOrPreview(m),
      why:
          'Canonical category: ${item.classification.category}. Sender kind: ${item.senderIdentity?.identityKind ?? 'unknown'}.',
      citation: _citation(m),
      envelope: m,
      icon: Icons.trending_up_rounded,
    );
  }

  static String _subjectOrPreview(MessageEnvelope m) {
    final subject = m.subject.trim();
    if (subject.isNotEmpty) return subject;
    final preview = m.bodyPreview.trim();
    return preview.isEmpty ? '(no subject)' : preview;
  }

  static String _citation(MessageEnvelope m) {
    final sender = _senderLabel(m);
    final subject = _subjectOrPreview(m);
    return '$sender: $subject';
  }
}

class _InsightSignal {
  const _InsightSignal({
    required this.title,
    required this.body,
    required this.why,
    required this.citation,
    required this.envelope,
    required this.icon,
  });

  final String title;
  final String body;
  final String why;
  final String citation;
  final MessageEnvelope envelope;
  final IconData icon;
}

class _ProjectSignal {
  const _ProjectSignal({
    required this.label,
    required this.count,
    required this.lastSeenMs,
    required this.participants,
    required this.citations,
  });

  final String label;
  final int count;
  final int lastSeenMs;
  final List<String> participants;
  final List<MessageEnvelope> citations;
}

class _RelationshipSignal {
  const _RelationshipSignal({
    required this.label,
    required this.email,
    required this.personId,
    required this.count,
    required this.lastSeenMs,
    required this.openCount,
    required this.taskCount,
    required this.recent,
    required this.projectLabels,
  });

  final String label;
  final String email;
  final String? personId;
  final int count;
  final int lastSeenMs;
  final int openCount;
  final int taskCount;
  final List<MessageEnvelope> recent;
  final List<String> projectLabels;
}

class _CommandActionButton extends StatelessWidget {
  const _CommandActionButton({
    required this.icon,
    required this.label,
    required this.onTap,
  });

  final IconData icon;
  final String label;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return SizedBox(
      height: 44,
      child: FilledButton.icon(
        onPressed: onTap,
        icon: Icon(icon, size: 18),
        label: Text(label),
        style: FilledButton.styleFrom(
          backgroundColor: MezaColors.surfaceRaised,
          foregroundColor: MezaColors.inkPrimary,
          shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(8)),
        ),
      ),
    );
  }
}

class _AskBox extends StatelessWidget {
  const _AskBox({required this.controller, required this.onSubmit});

  final TextEditingController controller;
  final ValueChanged<String> onSubmit;

  @override
  Widget build(BuildContext context) {
    return TextField(
      controller: controller,
      minLines: 1,
      maxLines: 2,
      textInputAction: TextInputAction.send,
      onSubmitted: onSubmit,
      style: MezaTypography.bodyLarge.copyWith(color: MezaColors.inkPrimary),
      decoration: InputDecoration(
        prefixIcon: const Icon(Icons.auto_awesome_rounded),
        suffixIcon: IconButton(
          tooltip: 'ask',
          onPressed: () => onSubmit(controller.text),
          icon: const Icon(Icons.arrow_upward_rounded),
        ),
        hintText: 'Ask what you owe, who changed, or what to clear',
        hintStyle: MezaTypography.bodyMedium.copyWith(
          color: MezaColors.inkSubtle,
        ),
        filled: true,
        fillColor: MezaColors.surfaceRaised,
        border: OutlineInputBorder(
          borderRadius: BorderRadius.circular(8),
          borderSide: BorderSide.none,
        ),
      ),
    );
  }
}

class _SyncCapabilityStrip extends StatelessWidget {
  const _SyncCapabilityStrip({required this.snapshot});

  final _CommandCenterSnapshot snapshot;

  @override
  Widget build(BuildContext context) {
    final chips = <_CapabilityChipData>[
      const _CapabilityChipData(
        label: 'mail connected',
        icon: Icons.mark_email_read_outlined,
        state: _CapabilityState.done,
      ),
      _CapabilityChipData(
        label: 'reading threads',
        icon: Icons.sync_rounded,
        state: snapshot.totalMessages > 0
            ? _CapabilityState.done
            : snapshot.syncHasFailed
                ? _CapabilityState.attention
                : _CapabilityState.working,
      ),
      _CapabilityChipData(
        label: 'people mapped',
        icon: Icons.people_alt_outlined,
        state: snapshot.relationships.isNotEmpty
            ? _CapabilityState.done
            : _CapabilityState.working,
      ),
      _CapabilityChipData(
        label: 'commitments found',
        icon: Icons.assignment_turned_in_outlined,
        state: snapshot.openTaskCount > 0 || snapshot.commitments.isNotEmpty
            ? _CapabilityState.done
            : snapshot.totalMessages > 0
                ? _CapabilityState.waiting
                : _CapabilityState.working,
      ),
      _CapabilityChipData(
        label: 'actions ready',
        icon: Icons.fact_check_outlined,
        state: snapshot.pendingOutboundCount > 0 || snapshot.needsMe > 0
            ? _CapabilityState.done
            : _CapabilityState.waiting,
      ),
    ];

    return Wrap(
      spacing: 8,
      runSpacing: 8,
      children: chips.map((chip) => _CapabilityChip(data: chip)).toList(),
    );
  }
}

enum _CapabilityState { done, working, waiting, attention }

class _CapabilityChipData {
  const _CapabilityChipData({
    required this.label,
    required this.icon,
    required this.state,
  });

  final String label;
  final IconData icon;
  final _CapabilityState state;
}

class _CapabilityChip extends StatelessWidget {
  const _CapabilityChip({required this.data});

  final _CapabilityChipData data;

  @override
  Widget build(BuildContext context) {
    final color = switch (data.state) {
      _CapabilityState.done => MezaColors.accentEmerald,
      _CapabilityState.working => MezaColors.accentStone,
      _CapabilityState.waiting => MezaColors.inkSubtle,
      _CapabilityState.attention => MezaColors.accentEmber,
    };
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
      decoration: BoxDecoration(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.circular(8),
        border: Border.all(color: color.withValues(alpha: 0.28)),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(data.icon, size: 15, color: color),
          const SizedBox(width: 6),
          Text(
            data.label,
            style: MezaTypography.labelSmall.copyWith(
              color: MezaColors.inkMuted,
            ),
          ),
        ],
      ),
    );
  }
}

class _MetricTile extends StatelessWidget {
  const _MetricTile({
    required this.label,
    required this.value,
    required this.icon,
    this.onTap,
  });

  final String label;
  final String value;
  final IconData icon;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final content = Container(
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.circular(8),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisAlignment: MainAxisAlignment.spaceBetween,
        children: [
          Icon(icon, color: MezaColors.accentEmerald, size: 20),
          Text(
            value,
            style: MezaTypography.titleLarge.copyWith(
              color: MezaColors.inkPrimary,
            ),
          ),
          Text(
            label,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: MezaTypography.labelMedium.copyWith(
              color: MezaColors.inkMuted,
            ),
          ),
        ],
      ),
    );
    if (onTap == null) return content;
    return Material(
      color: Colors.transparent,
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(8),
        child: content,
      ),
    );
  }
}

class _SectionHeader extends StatelessWidget {
  const _SectionHeader({
    required this.title,
    required this.action,
    required this.onAction,
  });

  final String title;
  final String action;
  final VoidCallback? onAction;

  @override
  Widget build(BuildContext context) {
    return Row(
      children: [
        Expanded(
          child: Text(
            title,
            style: MezaTypography.titleMedium.copyWith(
              color: MezaColors.inkPrimary,
            ),
          ),
        ),
        TextButton(onPressed: onAction, child: Text(action)),
      ],
    );
  }
}

class _ThreadSignalTile extends StatelessWidget {
  const _ThreadSignalTile({required this.envelope, required this.onTap});

  final MessageEnvelope envelope;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final sender = _CommandCenterSnapshot._senderLabel(envelope);
    return ListTile(
      onTap: onTap,
      contentPadding: const EdgeInsets.symmetric(horizontal: 12, vertical: 4),
      tileColor: MezaColors.surfaceRaised,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(8)),
      leading: const Icon(Icons.mark_email_unread_outlined),
      title: Text(
        sender,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: MezaTypography.labelLarge.copyWith(color: MezaColors.inkPrimary),
      ),
      subtitle: Text(
        envelope.subject.isEmpty ? envelope.bodyPreview : envelope.subject,
        maxLines: 2,
        overflow: TextOverflow.ellipsis,
        style: MezaTypography.bodySmall.copyWith(color: MezaColors.inkMuted),
      ),
      trailing: const Icon(Icons.chevron_right_rounded),
    );
  }
}

class _InsightSignalTile extends StatelessWidget {
  const _InsightSignalTile({
    required this.signal,
    required this.onTap,
  });

  final _InsightSignal signal;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Material(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.circular(8),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.all(12),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Icon(signal.icon, color: MezaColors.accentEmerald, size: 20),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        signal.title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: MezaTypography.labelLarge.copyWith(
                          color: MezaColors.inkPrimary,
                        ),
                      ),
                      const SizedBox(height: 2),
                      Text(
                        signal.body,
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                        style: MezaTypography.bodySmall.copyWith(
                          color: MezaColors.inkMuted,
                        ),
                      ),
                      const SizedBox(height: 6),
                      Text(
                        'Why: ${signal.why}',
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                        style: MezaTypography.labelSmall.copyWith(
                          color: MezaColors.inkSubtle,
                        ),
                      ),
                      const SizedBox(height: 2),
                      Text(
                        'Citation: ${signal.citation}',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: MezaTypography.labelSmall.copyWith(
                          color: MezaColors.inkSubtle,
                        ),
                      ),
                    ],
                  ),
                ),
                const SizedBox(width: 6),
                const Icon(
                  Icons.chevron_right_rounded,
                  color: MezaColors.inkMuted,
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _ProjectSignalTile extends StatelessWidget {
  const _ProjectSignalTile({
    required this.project,
    required this.onTap,
  });

  final _ProjectSignal project;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final people = project.participants.isEmpty
        ? 'No people mapped yet'
        : project.participants.join(', ');
    final cited = project.citations
        .map(_CommandCenterSnapshot._citation)
        .take(2)
        .join(' | ');
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Material(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.circular(8),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.all(12),
            child: Row(
              children: [
                const Icon(
                  Icons.account_tree_outlined,
                  color: MezaColors.accentEmerald,
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        project.label,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: MezaTypography.labelLarge.copyWith(
                          color: MezaColors.inkPrimary,
                        ),
                      ),
                      const SizedBox(height: 2),
                      Text(
                        '${project.count} recent messages | $people',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: MezaTypography.bodySmall.copyWith(
                          color: MezaColors.inkMuted,
                        ),
                      ),
                      if (cited.isNotEmpty) ...[
                        const SizedBox(height: 6),
                        Text(
                          'Citations: $cited',
                          maxLines: 2,
                          overflow: TextOverflow.ellipsis,
                          style: MezaTypography.labelSmall.copyWith(
                            color: MezaColors.inkSubtle,
                          ),
                        ),
                      ],
                    ],
                  ),
                ),
                const Icon(Icons.search_rounded, color: MezaColors.inkMuted),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _ProjectMailSheet extends StatelessWidget {
  const _ProjectMailSheet({
    required this.project,
    required this.onOpen,
  });

  final _ProjectSignal project;
  final ValueChanged<MessageEnvelope> onOpen;

  @override
  Widget build(BuildContext context) {
    final citations = project.citations;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _SheetHandle(title: project.label),
        Padding(
          padding: const EdgeInsets.fromLTRB(20, 0, 20, 12),
          child: Text(
            '${citations.length} cited mail${citations.length == 1 ? '' : 's'}',
            style: MezaTypography.bodySmall.copyWith(
              color: MezaColors.inkMuted,
            ),
          ),
        ),
        Expanded(
          child: ListView.separated(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 24),
            itemCount: citations.length,
            separatorBuilder: (_, __) => const SizedBox(height: 8),
            itemBuilder: (context, i) {
              final envelope = citations[i];
              return _SearchResultTile(
                result: _SearchResult(
                  envelope: envelope,
                  matchedVia: 'project citation',
                  why: 'cited by ${project.label}',
                ),
                onTap: () => onOpen(envelope),
              );
            },
          ),
        ),
      ],
    );
  }
}

class _RelationshipSignalTile extends StatelessWidget {
  const _RelationshipSignalTile({
    required this.signal,
    required this.onTap,
  });

  final _RelationshipSignal signal;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Material(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.circular(8),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onTap,
          child: Padding(
            padding: const EdgeInsets.all(12),
            child: Row(
              children: [
                const Icon(
                  Icons.person_search_rounded,
                  color: MezaColors.inkMuted,
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        signal.label,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: MezaTypography.labelLarge.copyWith(
                          color: MezaColors.inkPrimary,
                        ),
                      ),
                      Text(
                        [
                          '${signal.count} recent messages',
                          '${signal.openCount} open',
                          if (signal.taskCount > 0)
                            '${signal.taskCount} reminder${signal.taskCount == 1 ? '' : 's'}',
                          if (signal.projectLabels.isNotEmpty)
                            signal.projectLabels.take(2).join(', '),
                        ].join(' - '),
                        style: MezaTypography.bodySmall.copyWith(
                          color: MezaColors.inkMuted,
                        ),
                      ),
                    ],
                  ),
                ),
                Flexible(
                  child: Text(
                    signal.email,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    textAlign: TextAlign.right,
                    style: MezaTypography.bodySmall.copyWith(
                      color: MezaColors.inkSubtle,
                    ),
                  ),
                ),
                const SizedBox(width: 4),
                const Icon(
                  Icons.chevron_right_rounded,
                  color: MezaColors.inkMuted,
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _RelationshipProfileSheet extends ConsumerStatefulWidget {
  const _RelationshipProfileSheet({required this.signal});

  final _RelationshipSignal signal;

  @override
  ConsumerState<_RelationshipProfileSheet> createState() =>
      _RelationshipProfileSheetState();
}

class _RelationshipProfileSheetState
    extends ConsumerState<_RelationshipProfileSheet> {
  final _factCtrl = TextEditingController();
  Future<List<RelationshipFact>>? _factsFuture;

  @override
  void initState() {
    super.initState();
    _reloadFacts();
  }

  @override
  void dispose() {
    _factCtrl.dispose();
    super.dispose();
  }

  void _reloadFacts() {
    _factsFuture = _loadFacts();
  }

  Future<List<RelationshipFact>> _loadFacts() async {
    final store = await ref.read(mailStoreProvider.future);
    final local = await store.relationshipFactsForEmail(widget.signal.email);
    final userId = ref.read(currentUserIdProvider);
    final personKey = MailStore.relationshipPersonKeyForEmail(
      widget.signal.email,
    );
    if (userId.isEmpty || personKey.isEmpty) return local;

    final remote = await ref.read(gatewayClientProvider).listUnderstanding(
          userId: userId,
          entityType: 'memory_fact',
          subjectKey: personKey,
          limit: 50,
        );
    final byId = <String, RelationshipFact>{
      for (final fact in local) fact.id: fact,
    };
    for (final entity in remote) {
      byId.putIfAbsent(entity.id, () => _factFromGateway(entity, personKey));
    }
    final merged = byId.values.toList(growable: false)
      ..sort((a, b) => b.updatedAtMs.compareTo(a.updatedAtMs));
    return merged;
  }

  RelationshipFact _factFromGateway(
    GatewayUnderstandingEntity entity,
    String personKey,
  ) {
    final attrs = entity.attributesJson;
    final label = (attrs['label'] as String?)?.trim();
    final source = (attrs['source'] as String?)?.trim();
    return RelationshipFact(
      id: entity.id,
      personKey: personKey,
      label: label == null || label.isEmpty ? entity.title : label,
      value: entity.body,
      source: source == null || source.isEmpty ? 'gateway memory' : source,
      sourceMessageId: entity.sourceMessageId,
      sourceThreadId: entity.sourceThreadId,
      confidence: entity.confidence,
      createdAtMs: entity.createdAt.millisecondsSinceEpoch,
      updatedAtMs: entity.updatedAt.millisecondsSinceEpoch,
      deletedAtMs: entity.deletedAt?.millisecondsSinceEpoch,
    );
  }

  Future<void> _saveFact() async {
    final value = _factCtrl.text.trim();
    if (value.isEmpty) return;
    final personKey = MailStore.relationshipPersonKeyForEmail(
      widget.signal.email,
    );
    final store = await ref.read(mailStoreProvider.future);
    final fact = await store.saveRelationshipFactForEmail(
      email: widget.signal.email,
      label: 'note',
      value: value,
      source: 'user correction',
      sourceMessageId:
          widget.signal.recent.isEmpty ? null : widget.signal.recent.first.id,
      sourceThreadId: widget.signal.recent.isEmpty
          ? null
          : widget.signal.recent.first.threadId,
    );
    await _upsertGatewayFact(fact, personKey);
    _factCtrl.clear();
    if (!mounted) return;
    setState(_reloadFacts);
  }

  Future<void> _deleteFact(RelationshipFact fact) async {
    final store = await ref.read(mailStoreProvider.future);
    await store.deleteRelationshipFact(fact.id);
    await _forgetGatewayFact(fact.id);
    if (!mounted) return;
    setState(_reloadFacts);
  }

  Future<void> _showFactHistory(RelationshipFact fact) async {
    final userId = ref.read(currentUserIdProvider);
    if (userId.isEmpty) return;
    final corrections =
        await ref.read(gatewayClientProvider).listUnderstandingCorrections(
              userId: userId,
              id: fact.id,
            );
    if (!mounted) return;
    await showModalBottomSheet<void>(
      context: context,
      backgroundColor: MezaColors.surfaceVoid,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(18)),
      ),
      builder: (context) => Padding(
        padding: const EdgeInsets.fromLTRB(20, 12, 20, 24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const _SheetHandle(title: 'memory history'),
            Text(
              fact.value,
              style: MezaTypography.bodySmall.copyWith(
                color: MezaColors.inkPrimary,
                height: 1.4,
              ),
            ),
            const SizedBox(height: 14),
            if (corrections.isEmpty)
              Text(
                'No correction events have been recorded for this fact yet.',
                style: MezaTypography.bodySmall.copyWith(
                  color: MezaColors.inkMuted,
                  height: 1.45,
                ),
              )
            else
              ...corrections.take(8).map(
                    (correction) => ListTile(
                      contentPadding: EdgeInsets.zero,
                      dense: true,
                      leading: const Icon(
                        Icons.history_rounded,
                        color: MezaColors.accentEmerald,
                      ),
                      title: Text(
                        correction.correctionType,
                        style: MezaTypography.labelLarge.copyWith(
                          color: MezaColors.inkPrimary,
                        ),
                      ),
                      subtitle: Text(
                        _correctionSummary(correction),
                        style: MezaTypography.bodySmall.copyWith(
                          color: MezaColors.inkMuted,
                          height: 1.35,
                        ),
                      ),
                    ),
                  ),
          ],
        ),
      ),
    );
  }

  Future<void> _upsertGatewayFact(
    RelationshipFact fact,
    String personKey,
  ) async {
    final userId = ref.read(currentUserIdProvider);
    if (userId.isEmpty || personKey.isEmpty) return;
    try {
      await ref.read(gatewayClientProvider).upsertUnderstanding(
            userId: userId,
            id: fact.id,
            entityType: 'memory_fact',
            subjectKey: personKey,
            title: fact.label,
            body: fact.value,
            attributesJson: <String, dynamic>{
              'label': fact.label,
              'source': fact.source,
              'person_key': personKey,
            },
            sourceMessageId: fact.sourceMessageId,
            sourceThreadId: fact.sourceThreadId,
            citations: [
              if (fact.sourceMessageId != null || fact.sourceThreadId != null)
                <String, dynamic>{
                  if (fact.sourceMessageId != null)
                    'message_id': fact.sourceMessageId,
                  if (fact.sourceThreadId != null)
                    'thread_id': fact.sourceThreadId,
                },
            ],
            provenanceJson: const <String, dynamic>{
              'source': 'relationship_profile_user_fact',
            },
            confidence: fact.confidence,
            lastSeenUnix: fact.updatedAtMs ~/ 1000,
          );
    } catch (e) {
      debugPrint('Gateway fact upsert failed: $e');
    }
  }

  Future<void> _forgetGatewayFact(String id) async {
    final userId = ref.read(currentUserIdProvider);
    if (userId.isEmpty) return;
    try {
      await ref.read(gatewayClientProvider).forgetUnderstanding(
            userId: userId,
            id: id,
            reason: 'forgotten from relationship profile',
          );
    } catch (e) {
      debugPrint('Gateway fact forget failed: $e');
    }
  }

  @override
  Widget build(BuildContext context) {
    final signal = widget.signal;
    final understanding = inferRelationshipUnderstanding(signal.recent);
    final openCount = signal.openCount + signal.taskCount;
    final openCopy = openCount == 0
        ? 'Nothing appears to need a reply or reminder right now.'
        : '$openCount open loop${openCount == 1 ? '' : 's'}: ${signal.openCount} unread and ${signal.taskCount} reminder${signal.taskCount == 1 ? '' : 's'}.';
    final projectCopy = signal.projectLabels.isEmpty
        ? 'No repeated project cluster is strong enough yet.'
        : signal.projectLabels.join(', ');
    final nextMove = signal.openCount > 0
        ? 'Open the newest unread thread and draft only from cited context.'
        : understanding.deadlines.isNotEmpty
            ? 'Review the time-sensitive thread and answer with a concrete next step.'
            : understanding.friction.isNotEmpty
                ? 'Use a careful, direct reply. Acknowledge the blocker before proposing action.'
                : signal.taskCount > 0
                    ? 'Review the reminder before reaching out.'
                    : 'Keep context warm; no outreach is suggested from cached mail alone.';
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const _SheetHandle(title: 'relationship context'),
        Expanded(
          child: ListView(
            padding: const EdgeInsets.fromLTRB(20, 0, 20, 28),
            children: [
              Text(
                signal.label,
                style: MezaTypography.displaySmall.copyWith(
                  color: MezaColors.inkPrimary,
                ),
              ),
              const SizedBox(height: 4),
              Text(
                signal.email,
                style: MezaTypography.bodyMedium.copyWith(
                  color: MezaColors.inkMuted,
                ),
              ),
              const SizedBox(height: 18),
              _RelationshipProfileBlock(
                icon: Icons.timeline_rounded,
                title: 'Current context',
                body:
                    'Cached mail shows ${signal.count} recent message${signal.count == 1 ? '' : 's'}. Last touch: ${_relative(signal.lastSeenMs)}. Project signals: $projectCopy.',
              ),
              _RelationshipProfileBlock(
                icon: Icons.mark_email_unread_outlined,
                title: 'Open loop',
                body: openCopy,
              ),
              _RelationshipProfileBlock(
                icon: Icons.assistant_direction_rounded,
                title: 'Suggested next move',
                body: nextMove,
              ),
              _RelationshipProfileBlock(
                icon: Icons.record_voice_over_outlined,
                title: 'Tone guidance',
                body:
                    '${understanding.toneGuidance} Basis: ${understanding.toneBasis}. Confidence ${(understanding.toneConfidence * 100).round()}%.',
              ),
              _RelationshipInsightListBlock(
                icon: Icons.assignment_returned_outlined,
                title: 'Open asks and promises',
                insights: [
                  ...understanding.deadlines,
                  ...understanding.openAsks,
                  ...understanding.promises,
                ],
                emptyText:
                    'No cited ask, deadline, or promise is strong enough in cached mail yet.',
              ),
              _RelationshipInsightListBlock(
                icon: Icons.gavel_outlined,
                title: 'Decisions',
                insights: understanding.decisions,
                emptyText:
                    'No cited decision or approval signal is strong enough yet.',
              ),
              _RelationshipInsightListBlock(
                icon: Icons.report_problem_outlined,
                title: 'Friction and risk',
                insights: understanding.friction,
                emptyText:
                    'No urgency, blocker, or concern signal is strong enough yet.',
              ),
              _RelationshipFactsBlock(
                controller: _factCtrl,
                factsFuture: _factsFuture,
                onSave: _saveFact,
                onDelete: _deleteFact,
                onHistory: _showFactHistory,
              ),
              _RelationshipTimelineBlock(messages: signal.recent),
              const _RelationshipProfileBlock(
                icon: Icons.shield_outlined,
                title: 'What would be weird to say',
                body:
                    'Do not turn heuristic tone or friction signals into durable memory unless the user saves them. Do not claim personal history, intent, promises, or preferences unless cited or saved.',
              ),
            ],
          ),
        ),
      ],
    );
  }

  static String _relative(int ms) {
    if (ms <= 0) return 'not cached yet';
    final d =
        DateTime.now().difference(DateTime.fromMillisecondsSinceEpoch(ms));
    if (d.inMinutes < 1) return 'just now';
    if (d.inHours < 1) return '${d.inMinutes} min ago';
    if (d.inDays < 1) return '${d.inHours} h ago';
    return '${d.inDays} d ago';
  }

  static String _correctionSummary(GatewayUnderstandingCorrection correction) {
    final beforeBody = (correction.beforeJson['body'] as String?)?.trim() ?? '';
    final afterBody = (correction.afterJson['body'] as String?)?.trim() ?? '';
    final note = correction.note?.trim();
    final changed = beforeBody.isNotEmpty && afterBody.isNotEmpty
        ? 'Changed "$beforeBody" to "$afterBody".'
        : afterBody.isNotEmpty
            ? 'Set value to "$afterBody".'
            : 'Recorded a memory correction.';
    final when = _relative(correction.createdAt.millisecondsSinceEpoch);
    if (note != null && note.isNotEmpty) return '$changed Note: $note ($when)';
    return '$changed $when';
  }
}

class _RelationshipFactsBlock extends StatelessWidget {
  const _RelationshipFactsBlock({
    required this.controller,
    required this.factsFuture,
    required this.onSave,
    required this.onDelete,
    required this.onHistory,
  });

  final TextEditingController controller;
  final Future<List<RelationshipFact>>? factsFuture;
  final VoidCallback onSave;
  final ValueChanged<RelationshipFact> onDelete;
  final ValueChanged<RelationshipFact> onHistory;

  @override
  Widget build(BuildContext context) {
    return Container(
      margin: const EdgeInsets.only(bottom: 10),
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.circular(8),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              const Icon(Icons.psychology_alt_outlined,
                  color: MezaColors.accentEmerald),
              const SizedBox(width: 12),
              Text(
                'Saved memory',
                style: MezaTypography.labelLarge.copyWith(
                  color: MezaColors.inkPrimary,
                ),
              ),
            ],
          ),
          const SizedBox(height: 10),
          FutureBuilder<List<RelationshipFact>>(
            future: factsFuture,
            builder: (context, snap) {
              final facts = snap.data ?? const <RelationshipFact>[];
              if (facts.isEmpty) {
                return Text(
                  'No durable facts saved yet. Add only facts you would want Meza to reuse.',
                  style: MezaTypography.bodySmall.copyWith(
                    color: MezaColors.inkMuted,
                    height: 1.45,
                  ),
                );
              }
              return Column(
                children: facts
                    .map(
                      (fact) => ListTile(
                        dense: true,
                        contentPadding: EdgeInsets.zero,
                        title: Text(
                          fact.value,
                          style: MezaTypography.bodySmall.copyWith(
                            color: MezaColors.inkPrimary,
                          ),
                        ),
                        subtitle: Text(
                          'Source: ${fact.source}',
                          style: MezaTypography.labelSmall.copyWith(
                            color: MezaColors.inkSubtle,
                          ),
                        ),
                        trailing: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            IconButton(
                              tooltip: 'memory history',
                              icon: const Icon(Icons.history_rounded),
                              color: MezaColors.inkMuted,
                              onPressed: () => onHistory(fact),
                            ),
                            IconButton(
                              tooltip: 'forget fact',
                              icon: const Icon(Icons.delete_outline_rounded),
                              color: MezaColors.inkMuted,
                              onPressed: () => onDelete(fact),
                            ),
                          ],
                        ),
                      ),
                    )
                    .toList(growable: false),
              );
            },
          ),
          const SizedBox(height: 10),
          TextField(
            controller: controller,
            minLines: 1,
            maxLines: 2,
            textInputAction: TextInputAction.done,
            onSubmitted: (_) => onSave(),
            style:
                MezaTypography.bodySmall.copyWith(color: MezaColors.inkPrimary),
            decoration: InputDecoration(
              hintText: 'Teach one reusable fact',
              hintStyle: MezaTypography.bodySmall.copyWith(
                color: MezaColors.inkSubtle,
              ),
              suffixIcon: IconButton(
                tooltip: 'save fact',
                onPressed: onSave,
                icon: const Icon(Icons.check_rounded),
              ),
              filled: true,
              fillColor: MezaColors.surfaceVoid,
              border: OutlineInputBorder(
                borderRadius: BorderRadius.circular(8),
                borderSide: BorderSide.none,
              ),
            ),
          ),
        ],
      ),
    );
  }
}

class _RelationshipInsightListBlock extends StatelessWidget {
  const _RelationshipInsightListBlock({
    required this.icon,
    required this.title,
    required this.insights,
    required this.emptyText,
  });

  final IconData icon;
  final String title;
  final List<MailInsight> insights;
  final String emptyText;

  @override
  Widget build(BuildContext context) {
    return Container(
      margin: const EdgeInsets.only(bottom: 10),
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.circular(8),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(icon, color: MezaColors.accentEmerald),
              const SizedBox(width: 12),
              Text(
                title,
                style: MezaTypography.labelLarge.copyWith(
                  color: MezaColors.inkPrimary,
                ),
              ),
            ],
          ),
          const SizedBox(height: 8),
          if (insights.isEmpty)
            Text(
              emptyText,
              style: MezaTypography.bodySmall.copyWith(
                color: MezaColors.inkMuted,
                height: 1.45,
              ),
            )
          else
            ...insights.take(4).map(
                  (insight) => Padding(
                    padding: const EdgeInsets.only(top: 8),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          insight.title,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: MezaTypography.labelMedium.copyWith(
                            color: MezaColors.inkPrimary,
                          ),
                        ),
                        const SizedBox(height: 2),
                        Text(
                          insight.why,
                          maxLines: 2,
                          overflow: TextOverflow.ellipsis,
                          style: MezaTypography.bodySmall.copyWith(
                            color: MezaColors.inkMuted,
                            height: 1.35,
                          ),
                        ),
                        const SizedBox(height: 2),
                        Text(
                          'Citation: ${insight.citation}',
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: MezaTypography.labelSmall.copyWith(
                            color: MezaColors.inkSubtle,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
        ],
      ),
    );
  }
}

class _RelationshipTimelineBlock extends StatelessWidget {
  const _RelationshipTimelineBlock({required this.messages});

  final List<MessageEnvelope> messages;

  @override
  Widget build(BuildContext context) {
    return Container(
      margin: const EdgeInsets.only(bottom: 10),
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.circular(8),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              const Icon(Icons.history_rounded,
                  color: MezaColors.accentEmerald),
              const SizedBox(width: 12),
              Text(
                'Recent timeline',
                style: MezaTypography.labelLarge.copyWith(
                  color: MezaColors.inkPrimary,
                ),
              ),
            ],
          ),
          const SizedBox(height: 8),
          if (messages.isEmpty)
            Text(
              'No timeline is cached yet.',
              style: MezaTypography.bodySmall.copyWith(
                color: MezaColors.inkMuted,
              ),
            )
          else
            ...messages.take(5).map(
                  (m) => Padding(
                    padding: const EdgeInsets.only(top: 8),
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Icon(
                          m.unread
                              ? Icons.mark_email_unread_outlined
                              : Icons.mail_outline_rounded,
                          size: 16,
                          color: MezaColors.inkMuted,
                        ),
                        const SizedBox(width: 8),
                        Expanded(
                          child: Text(
                            _CommandCenterSnapshot._citation(m),
                            maxLines: 2,
                            overflow: TextOverflow.ellipsis,
                            style: MezaTypography.bodySmall.copyWith(
                              color: MezaColors.inkMuted,
                              height: 1.35,
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
        ],
      ),
    );
  }
}

class _RelationshipProfileBlock extends StatelessWidget {
  const _RelationshipProfileBlock({
    required this.icon,
    required this.title,
    required this.body,
  });

  final IconData icon;
  final String title;
  final String body;

  @override
  Widget build(BuildContext context) {
    return Container(
      margin: const EdgeInsets.only(bottom: 10),
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.circular(8),
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Icon(icon, color: MezaColors.accentEmerald),
          const SizedBox(width: 12),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  title,
                  style: MezaTypography.labelLarge.copyWith(
                    color: MezaColors.inkPrimary,
                  ),
                ),
                const SizedBox(height: 4),
                Text(
                  body,
                  style: MezaTypography.bodySmall.copyWith(
                    color: MezaColors.inkMuted,
                    height: 1.45,
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _EmptyCommandMessage extends StatelessWidget {
  const _EmptyCommandMessage({required this.text});

  final String text;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.circular(8),
      ),
      child: Text(
        text,
        style: MezaTypography.bodyMedium.copyWith(color: MezaColors.inkMuted),
      ),
    );
  }
}

class _ActionQueueSheet extends ConsumerWidget {
  const _ActionQueueSheet({
    required this.drafts,
    required this.onTapDraft,
  });

  final List<Draft> drafts;
  final ValueChanged<Draft> onTapDraft;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final storeAsync = ref.watch(mailStoreProvider);
    final client = ref.watch(gatewayClientProvider);
    final userId = ref.watch(currentUserIdProvider);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const _SheetHandle(title: 'action queue'),
        Expanded(
          child: storeAsync.when(
            data: (store) => FutureBuilder<_ActionQueueData>(
              future: _ActionQueueData.load(store, client, userId),
              builder: (context, snap) {
                final queue = snap.data ?? _ActionQueueData.empty();
                if (drafts.isEmpty &&
                    queue.serverPlans.isEmpty &&
                    queue.outbound.isEmpty &&
                    queue.failed.isEmpty) {
                  return const Center(
                    child: Padding(
                      padding: EdgeInsets.all(28),
                      child: Text(
                        'No pending approvals or provider actions.',
                        textAlign: TextAlign.center,
                        style: TextStyle(color: MezaColors.inkMuted),
                      ),
                    ),
                  );
                }
                final failed = queue.failed;
                final outbound = queue.outbound;
                return ListView(
                  padding: const EdgeInsets.fromLTRB(16, 0, 16, 24),
                  children: [
                    _QueueSectionHeader(
                      title: 'Needs attention',
                      count: failed.length,
                    ),
                    const SizedBox(height: 8),
                    if (failed.isEmpty)
                      const _QueueEmpty(text: 'No failed provider actions.')
                    else
                      ...failed.map((op) => _FailedQueueTile(op: op)),
                    const SizedBox(height: 20),
                    _QueueSectionHeader(
                      title: 'AI action plans',
                      count: queue.serverPlans.length,
                    ),
                    const SizedBox(height: 8),
                    if (queue.serverPlans.isEmpty)
                      const _QueueEmpty(text: 'No AI plans waiting.')
                    else
                      ...queue.serverPlans.map(
                        (plan) => _ActionPlanQueueTile(
                          record: plan,
                          store: store,
                          client: client,
                          userId: userId,
                        ),
                      ),
                    const SizedBox(height: 20),
                    _QueueSectionHeader(
                      title: 'Needs approval',
                      count: drafts.length,
                    ),
                    const SizedBox(height: 8),
                    if (drafts.isEmpty)
                      const _QueueEmpty(text: 'No draft replies waiting.')
                    else
                      ...drafts.map(
                        (draft) => _DraftQueueTile(
                          draft: draft,
                          onTap: () => onTapDraft(draft),
                        ),
                      ),
                    const SizedBox(height: 20),
                    _QueueSectionHeader(
                      title: 'Provider confirmation',
                      count: outbound.length,
                    ),
                    const SizedBox(height: 8),
                    if (outbound.isEmpty)
                      const _QueueEmpty(text: 'No local mail actions queued.')
                    else
                      ...outbound.map((op) => _OutboundQueueTile(op: op)),
                  ],
                );
              },
            ),
            loading: () => const Center(
              child: CircularProgressIndicator(
                color: MezaColors.accentEmerald,
                strokeWidth: 2,
              ),
            ),
            error: (_, __) => const Center(
              child: Padding(
                padding: EdgeInsets.all(28),
                child: Text(
                  'Action queue is unavailable on this device.',
                  textAlign: TextAlign.center,
                  style: TextStyle(color: MezaColors.inkMuted),
                ),
              ),
            ),
          ),
        ),
      ],
    );
  }
}

class _ActionQueueData {
  const _ActionQueueData({
    required this.serverPlans,
    required this.outbound,
    required this.failed,
  });

  final List<GatewayActionPlan> serverPlans;
  final List<OutboundOp> outbound;
  final List<FailedOutboundOp> failed;

  static const _empty = _ActionQueueData(
    serverPlans: [],
    outbound: [],
    failed: [],
  );

  static _ActionQueueData empty() => _empty;

  static Future<_ActionQueueData> load(
    MailStore store,
    GatewayClient client,
    String userId,
  ) async {
    final results = await Future.wait<Object>([
      store.pendingOutbound(),
      store.failedOutbound(),
      if (userId.isNotEmpty) client.listActionPlans(userId: userId),
    ]);
    final outbound = results[0] as List<OutboundOp>;
    final failed = results[1] as List<FailedOutboundOp>;
    final serverPlans = results.length > 2
        ? results[2] as List<GatewayActionPlan>
        : const <GatewayActionPlan>[];
    return _ActionQueueData(
      serverPlans: serverPlans,
      outbound: outbound,
      failed: failed,
    );
  }
}

class _QueueSectionHeader extends StatelessWidget {
  const _QueueSectionHeader({required this.title, required this.count});

  final String title;
  final int count;

  @override
  Widget build(BuildContext context) {
    return Row(
      children: [
        Text(
          title,
          style: MezaTypography.labelLarge.copyWith(
            color: MezaColors.inkPrimary,
            fontWeight: FontWeight.w700,
          ),
        ),
        const Spacer(),
        Text(
          count.toString(),
          style: MezaTypography.labelMedium.copyWith(
            color: MezaColors.inkMuted,
          ),
        ),
      ],
    );
  }
}

class _QueueEmpty extends StatelessWidget {
  const _QueueEmpty({required this.text});

  final String text;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.circular(8),
      ),
      child: Text(
        text,
        style: MezaTypography.bodyMedium.copyWith(color: MezaColors.inkMuted),
      ),
    );
  }
}

class _DraftQueueTile extends StatelessWidget {
  const _DraftQueueTile({required this.draft, required this.onTap});

  final Draft draft;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return _QueueTileShell(
      icon: Icons.edit_note_rounded,
      title: draft.body.isEmpty ? 'Draft reply' : draft.body,
      subtitle: 'Review, edit, approve, or discard',
      trailing: Icons.chevron_right_rounded,
      onTap: onTap,
    );
  }
}

class _ActionPlanQueueTile extends StatelessWidget {
  const _ActionPlanQueueTile({
    required this.record,
    required this.store,
    required this.client,
    required this.userId,
  });

  final GatewayActionPlan record;
  final MailStore store;
  final GatewayClient client;
  final String userId;

  @override
  Widget build(BuildContext context) {
    final plan = record.plan;
    final title = plan.draft?.trim().isNotEmpty == true
        ? plan.draft!.trim()
        : _labelForOp(plan.type);
    final citations = plan.citations.isEmpty
        ? 'no citations'
        : '${plan.citations.length} citation${plan.citations.length == 1 ? '' : 's'}';
    return Container(
      margin: const EdgeInsets.only(bottom: 8),
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.circular(8),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              const Icon(Icons.fact_check_outlined,
                  color: MezaColors.accentEmerald),
              const SizedBox(width: 10),
              Expanded(
                child: Text(
                  title,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: MezaTypography.labelLarge.copyWith(
                    color: MezaColors.inkPrimary,
                  ),
                ),
              ),
            ],
          ),
          const SizedBox(height: 6),
          Text(
            '${plan.reasoningSummary} · ${plan.risk} risk · $citations',
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
            style: MezaTypography.bodySmall.copyWith(
              color: MezaColors.inkMuted,
            ),
          ),
          const SizedBox(height: 10),
          Row(
            children: [
              TextButton(
                onPressed: () => _reject(context),
                child: const Text('Reject'),
              ),
              const Spacer(),
              FilledButton.icon(
                onPressed: () => _approve(context),
                icon: const Icon(Icons.check_rounded),
                label: const Text('Approve'),
              ),
            ],
          ),
        ],
      ),
    );
  }

  Future<void> _approve(BuildContext context) async {
    final accountId = record.accountId;
    if (accountId == null || accountId.isEmpty) {
      _snack(context, 'This plan is missing its mail account.');
      return;
    }
    final now = DateTime.now().millisecondsSinceEpoch;
    var queued = 0;
    for (final op in record.plan.providerOps) {
      if (op.provider != 'mail' || op.op.isEmpty) continue;
      final payload = Map<String, dynamic>.from(op.payload);
      payload['action_plan_id'] = record.plan.id;
      if (record.plannerRunId != null) {
        payload['planner_run_id'] = record.plannerRunId;
      }
      payload['model_version'] = payload['model_version'] ?? 'planner';
      payload['risk'] = record.plan.risk;
      payload['confidence'] = _confidenceScore(record.plan.confidence);
      payload['citations'] = record.plan.citations;
      await store.enqueueOutbound(
        accountId: accountId,
        op: op.op,
        payloadJson: jsonEncode(payload),
        idempotencyKey: '${record.plan.id}_${op.op}_$queued',
        nowMs: now,
      );
      queued++;
    }
    if (queued == 0) {
      if (!context.mounted) return;
      _snack(context, 'No supported provider operation found.');
      return;
    }
    await client.actionPlanFeedback(
      userId: userId,
      actionPlanId: record.plan.id,
      feedbackState: 'approved',
    );
    if (!context.mounted) return;
    _snack(context, queued == 1 ? 'Action queued.' : '$queued actions queued.');
  }

  Future<void> _reject(BuildContext context) async {
    await client.actionPlanFeedback(
      userId: userId,
      actionPlanId: record.plan.id,
      feedbackState: 'rejected',
    );
    if (!context.mounted) return;
    _snack(context, 'Plan rejected.');
  }

  void _snack(BuildContext context, String text) {
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text(text), duration: const Duration(seconds: 2)),
    );
  }

  double _confidenceScore(RecommendedConfidence confidence) =>
      switch (confidence) {
        RecommendedConfidence.high => 0.9,
        RecommendedConfidence.medium => 0.65,
        RecommendedConfidence.low => 0.35,
      };

  String _labelForOp(String op) => switch (op) {
        'archive' => 'Archive thread',
        'mark_read' => 'Update read state',
        'send_reply' => 'Send reply',
        'send_reply_all' => 'Send reply all',
        'forward_to_contact' => 'Forward email',
        'schedule_meeting' => 'Schedule meeting',
        'decline_meeting' => 'Decline meeting',
        'convert_to_task' => 'Create reminder',
        'unsubscribe' => 'Unsubscribe',
        'snooze' => 'Snooze thread',
        _ => op.replaceAll('_', ' '),
      };
}

class _OutboundQueueTile extends StatelessWidget {
  const _OutboundQueueTile({required this.op});

  final OutboundOp op;

  @override
  Widget build(BuildContext context) {
    return _QueueTileShell(
      icon: _iconForOp(op.op),
      title: _labelForOp(op.op),
      subtitle: op.lastError == null || op.lastError!.isEmpty
          ? (op.attempts == 0
              ? 'Waiting for provider confirmation'
              : 'Retrying after ${op.attempts} attempt${op.attempts == 1 ? '' : 's'}')
          : op.lastError!,
      trailing: Icons.sync_rounded,
    );
  }

  IconData _iconForOp(String op) => switch (op) {
        'archive' => Icons.archive_outlined,
        'mark_read' => Icons.mark_email_read_outlined,
        'send_reply' || 'send_reply_all' => Icons.reply_outlined,
        'forward_to_contact' => Icons.forward_outlined,
        'schedule_meeting' => Icons.event_available_outlined,
        'decline_meeting' => Icons.event_busy_outlined,
        'convert_to_task' => Icons.notifications_active_outlined,
        'unsubscribe' => Icons.unsubscribe_outlined,
        'snooze' => Icons.snooze_outlined,
        _ => Icons.cloud_sync_outlined,
      };

  String _labelForOp(String op) => switch (op) {
        'archive' => 'Archive thread',
        'mark_read' => 'Update read state',
        'send_reply' => 'Send reply',
        'send_reply_all' => 'Send reply all',
        'forward_to_contact' => 'Forward email',
        'schedule_meeting' => 'Schedule meeting',
        'decline_meeting' => 'Decline meeting',
        'convert_to_task' => 'Create reminder',
        'unsubscribe' => 'Unsubscribe',
        'snooze' => 'Snooze thread',
        _ => op.replaceAll('_', ' '),
      };
}

class _FailedQueueTile extends StatelessWidget {
  const _FailedQueueTile({required this.op});

  final FailedOutboundOp op;

  @override
  Widget build(BuildContext context) {
    return _QueueTileShell(
      icon: Icons.error_outline_rounded,
      title: _labelForOp(op.op),
      subtitle: op.error,
      trailing: Icons.lock_clock_rounded,
    );
  }

  String _labelForOp(String op) => switch (op) {
        'archive' => 'Archive failed',
        'mark_read' => 'Read-state update failed',
        'send_reply' => 'Reply failed',
        'send_reply_all' => 'Reply-all failed',
        'forward_to_contact' => 'Forward failed',
        'schedule_meeting' => 'Meeting schedule failed',
        'decline_meeting' => 'Meeting decline failed',
        'convert_to_task' => 'Reminder failed',
        'unsubscribe' => 'Unsubscribe failed',
        'snooze' => 'Snooze failed',
        _ => '${op.replaceAll('_', ' ')} failed',
      };
}

class _QueueTileShell extends StatelessWidget {
  const _QueueTileShell({
    required this.icon,
    required this.title,
    required this.subtitle,
    required this.trailing,
    this.onTap,
  });

  final IconData icon;
  final String title;
  final String subtitle;
  final IconData trailing;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: ListTile(
        onTap: onTap,
        tileColor: MezaColors.surfaceRaised,
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(8)),
        leading: Icon(icon, color: MezaColors.accentEmerald),
        title: Text(
          title,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: MezaTypography.labelLarge.copyWith(
            color: MezaColors.inkPrimary,
          ),
        ),
        subtitle: Text(
          subtitle,
          maxLines: 2,
          overflow: TextOverflow.ellipsis,
          style: MezaTypography.bodySmall.copyWith(color: MezaColors.inkMuted),
        ),
        trailing: Icon(trailing, color: MezaColors.inkMuted),
      ),
    );
  }
}

class _SearchResult {
  const _SearchResult({
    required this.envelope,
    required this.matchedVia,
    required this.why,
  });

  final MessageEnvelope envelope;
  final String matchedVia;
  final String why;
}

class _SearchFilterChip extends StatelessWidget {
  const _SearchFilterChip({
    required this.label,
    required this.selected,
    required this.onSelected,
  });

  final String label;
  final bool selected;
  final ValueChanged<bool> onSelected;

  @override
  Widget build(BuildContext context) {
    return FilterChip(
      label: Text(label),
      selected: selected,
      onSelected: onSelected,
      showCheckmark: false,
      backgroundColor: MezaColors.surfaceRaised,
      selectedColor: MezaColors.accentEmerald.withValues(alpha: 0.18),
      side: BorderSide(
        color: selected
            ? MezaColors.accentEmerald.withValues(alpha: 0.45)
            : MezaColors.inkSubtle.withValues(alpha: 0.18),
      ),
      labelStyle: MezaTypography.labelSmall.copyWith(
        color: selected ? MezaColors.inkPrimary : MezaColors.inkMuted,
      ),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(8)),
    );
  }
}

class _SearchResultTile extends StatelessWidget {
  const _SearchResultTile({
    required this.result,
    required this.onTap,
  });

  final _SearchResult result;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final envelope = result.envelope;
    final sender = _CommandCenterSnapshot._senderLabel(envelope);
    final subject =
        envelope.subject.isEmpty ? envelope.bodyPreview : envelope.subject;
    return Material(
      color: MezaColors.surfaceRaised,
      borderRadius: BorderRadius.circular(8),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.all(12),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(
                envelope.hasAttachments
                    ? Icons.attach_file_rounded
                    : Icons.search_rounded,
                color: MezaColors.accentEmerald,
                size: 20,
              ),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      sender,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: MezaTypography.labelLarge.copyWith(
                        color: MezaColors.inkPrimary,
                      ),
                    ),
                    const SizedBox(height: 2),
                    Text(
                      subject,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: MezaTypography.bodySmall.copyWith(
                        color: MezaColors.inkMuted,
                      ),
                    ),
                    const SizedBox(height: 6),
                    Text(
                      'Why: ${result.why} | ${result.matchedVia}',
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: MezaTypography.labelSmall.copyWith(
                        color: MezaColors.inkSubtle,
                      ),
                    ),
                    const SizedBox(height: 2),
                    Text(
                      'Citation: ${_CommandCenterSnapshot._citation(envelope)}',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: MezaTypography.labelSmall.copyWith(
                        color: MezaColors.inkSubtle,
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(width: 6),
              const Icon(
                Icons.chevron_right_rounded,
                color: MezaColors.inkMuted,
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _SearchSheet extends ConsumerStatefulWidget {
  const _SearchSheet({required this.initialQuery});

  final String initialQuery;

  @override
  ConsumerState<_SearchSheet> createState() => _SearchSheetState();
}

class _SearchSheetState extends ConsumerState<_SearchSheet> {
  late final TextEditingController _queryCtrl;
  late final TextEditingController _fromCtrl;
  Future<List<_SearchResult>>? _future;
  bool _onlyUnread = false;
  bool _onlyInbox = false;
  bool _onlyAttachments = false;
  bool _last30Days = false;

  @override
  void initState() {
    super.initState();
    _queryCtrl = TextEditingController(text: widget.initialQuery);
    _fromCtrl = TextEditingController();
    if (widget.initialQuery.trim().isNotEmpty) {
      _future = _search(widget.initialQuery);
    }
  }

  @override
  void dispose() {
    _queryCtrl.dispose();
    _fromCtrl.dispose();
    super.dispose();
  }

  Future<List<_SearchResult>> _search(String query) async {
    final q = query.trim();
    final fromNeedle = _fromCtrl.text.trim();
    final store = await ref.read(mailStoreProvider.future);
    final accounts = await store.listAccounts();
    final byId = <String, _SearchResult>{};
    final newerThanMs = _last30Days
        ? DateTime.now()
            .subtract(const Duration(days: 30))
            .millisecondsSinceEpoch
        : null;
    for (final account in accounts) {
      for (final result in await store.searchFiltered(
        q,
        accountId: account.id,
        limit: 30,
        onlyUnread: _onlyUnread,
        onlyInbox: _onlyInbox,
        onlyWithAttachments: _onlyAttachments,
        fromContains: fromNeedle.isEmpty ? null : fromNeedle,
        newerThanMs: newerThanMs,
      )) {
        byId[result.id] = _SearchResult(
          envelope: result,
          matchedVia:
              q.isEmpty ? 'filtered recent mail' : 'local encrypted index',
          why: _searchWhy(result, q),
        );
      }
    }

    if (q.isNotEmpty && ref.read(isOnlineProvider)) {
      final client = ref.read(gatewayClientProvider);
      final userId = ref.read(currentUserIdProvider);
      final hits = await client.searchMail(
        userId: userId,
        text: q,
        limit: 20,
        onlyUnread: _onlyUnread,
        onlyInbox: _onlyInbox,
        onlyWithAttachments: _onlyAttachments,
        fromContains: fromNeedle.isEmpty ? null : fromNeedle,
        newerThanUnix: newerThanMs == null ? null : newerThanMs ~/ 1000,
      );
      final hitByThread = <String, GatewaySearchHit>{
        for (final hit in hits) hit.threadId: hit,
      };
      final threadIds = hits
          .map((hit) => hit.threadId)
          .where((id) => id.isNotEmpty)
          .toList(growable: false);
      final serverEnvelopes = await store.latestByThreadIds(threadIds);
      final byThread = <String, MessageEnvelope>{
        for (final envelope in serverEnvelopes) envelope.threadId: envelope,
      };
      for (final hit in hits) {
        final envelope = byThread[hit.threadId];
        if (envelope != null) {
          if (_passesSearchFilters(envelope, newerThanMs)) {
            final serverHit = hitByThread[hit.threadId];
            byId[envelope.id] = _SearchResult(
              envelope: envelope,
              matchedVia: serverHit?.matchedVia ?? hit.matchedVia,
              why: serverHit?.why?.trim().isNotEmpty == true
                  ? serverHit!.why!
                  : _searchWhy(envelope, q),
            );
          }
        }
      }
    }

    final results = byId.values.toList(growable: false)
      ..sort((a, b) => b.envelope.sentAtMs.compareTo(a.envelope.sentAtMs));
    return results.take(50).toList(growable: false);
  }

  void _submit() {
    setState(() => _future = _search(_queryCtrl.text));
  }

  bool _passesSearchFilters(MessageEnvelope m, int? newerThanMs) {
    if (_onlyUnread && !m.unread) return false;
    if (_onlyInbox && m.folder != 'inbox') return false;
    if (_onlyAttachments && !m.hasAttachments) return false;
    if (newerThanMs != null && m.sentAtMs < newerThanMs) return false;
    final fromNeedle = _fromCtrl.text.trim().toLowerCase();
    if (fromNeedle.isNotEmpty) {
      final sender = [
        m.fromAddress,
        m.fromDisplay ?? '',
        m.resolvedDisplayName ?? '',
        m.fromDomain,
      ].join(' ').toLowerCase();
      if (!sender.contains(fromNeedle)) return false;
    }
    return true;
  }

  String _searchWhy(MessageEnvelope m, String query) {
    final q = query.trim().toLowerCase();
    final parts = <String>[];
    if (q.isEmpty) {
      parts.add('recent cached mail');
    } else {
      if (m.subject.toLowerCase().contains(q)) parts.add('subject match');
      if (m.bodyPreview.toLowerCase().contains(q)) parts.add('preview match');
      final sender = [
        m.fromAddress,
        m.fromDisplay ?? '',
        m.resolvedDisplayName ?? '',
        m.fromDomain,
      ].join(' ').toLowerCase();
      if (sender.contains(q)) parts.add('sender match');
    }
    if (_onlyUnread) parts.add('unread filter');
    if (_onlyInbox) parts.add('inbox filter');
    if (_onlyAttachments) parts.add('attachment filter');
    if (_last30Days) parts.add('last 30 days');
    if (_fromCtrl.text.trim().isNotEmpty) parts.add('sender/domain filter');
    return parts.isEmpty ? 'matched by gateway search' : parts.join(' + ');
  }

  @override
  Widget build(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const _SheetHandle(title: 'search mail'),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16),
          child: TextField(
            controller: _queryCtrl,
            autofocus: true,
            textInputAction: TextInputAction.search,
            onSubmitted: (_) => _submit(),
            style: MezaTypography.bodyLarge.copyWith(
              color: MezaColors.inkPrimary,
            ),
            decoration: InputDecoration(
              prefixIcon: const Icon(Icons.search_rounded),
              suffixIcon: IconButton(
                tooltip: 'search',
                onPressed: _submit,
                icon: const Icon(Icons.arrow_forward_rounded),
              ),
              hintText: 'Search names, subjects, or message text',
              filled: true,
              fillColor: MezaColors.surfaceRaised,
              border: OutlineInputBorder(
                borderRadius: BorderRadius.circular(8),
                borderSide: BorderSide.none,
              ),
            ),
          ),
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 10, 16, 0),
          child: TextField(
            controller: _fromCtrl,
            textInputAction: TextInputAction.search,
            onSubmitted: (_) => _submit(),
            style: MezaTypography.bodyMedium.copyWith(
              color: MezaColors.inkPrimary,
            ),
            decoration: InputDecoration(
              prefixIcon: const Icon(Icons.alternate_email_rounded),
              suffixIcon: IconButton(
                tooltip: 'apply sender filter',
                onPressed: _submit,
                icon: const Icon(Icons.filter_alt_rounded),
              ),
              hintText: 'Filter sender or domain',
              filled: true,
              fillColor: MezaColors.surfaceRaised,
              border: OutlineInputBorder(
                borderRadius: BorderRadius.circular(8),
                borderSide: BorderSide.none,
              ),
            ),
          ),
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 10, 16, 0),
          child: Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              _SearchFilterChip(
                label: 'Unread',
                selected: _onlyUnread,
                onSelected: (v) => setState(() => _onlyUnread = v),
              ),
              _SearchFilterChip(
                label: 'Inbox',
                selected: _onlyInbox,
                onSelected: (v) => setState(() => _onlyInbox = v),
              ),
              _SearchFilterChip(
                label: 'Attachments',
                selected: _onlyAttachments,
                onSelected: (v) => setState(() => _onlyAttachments = v),
              ),
              _SearchFilterChip(
                label: '30 days',
                selected: _last30Days,
                onSelected: (v) => setState(() => _last30Days = v),
              ),
            ],
          ),
        ),
        const SizedBox(height: 12),
        Expanded(
          child: FutureBuilder<List<_SearchResult>>(
            future: _future,
            builder: (context, snap) {
              if (_future == null) {
                return const _EmptyCommandMessage(
                  text:
                      'Search your mail by person, company, subject, or detail.',
                );
              }
              if (snap.connectionState == ConnectionState.waiting) {
                return const Center(
                  child: CircularProgressIndicator(
                    color: MezaColors.accentEmerald,
                    strokeWidth: 2,
                  ),
                );
              }
              final results = snap.data ?? const <_SearchResult>[];
              if (results.isEmpty) {
                return const _EmptyCommandMessage(
                    text: 'No matching mail found.');
              }
              return ListView.separated(
                padding: const EdgeInsets.fromLTRB(16, 0, 16, 24),
                itemCount: results.length,
                separatorBuilder: (_, __) => const SizedBox(height: 8),
                itemBuilder: (context, i) {
                  final result = results[i];
                  return _SearchResultTile(
                    result: result,
                    onTap: () => Navigator.of(context).push(
                      MaterialPageRoute<void>(
                        builder: (_) =>
                            EmailDetailView(envelope: result.envelope),
                      ),
                    ),
                  );
                },
              );
            },
          ),
        ),
      ],
    );
  }
}

class _CircleAction extends StatelessWidget {
  const _CircleAction({
    required this.icon,
    required this.tooltip,
    required this.onTap,
  });

  final IconData icon;
  final String tooltip;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return Material(
      color: MezaColors.surfaceRaised,
      shape: const CircleBorder(),
      child: IconButton(
        icon: Icon(icon, color: MezaColors.inkMuted, size: 20),
        onPressed: onTap,
        tooltip: tooltip,
        splashRadius: 22,
      ),
    );
  }
}

class _TopStack extends StatelessWidget {
  const _TopStack({
    required this.checkin,
    required this.nudge,
    required this.resurface,
  });

  final Widget? checkin;
  final Widget? nudge;
  final Widget? resurface;

  @override
  Widget build(BuildContext context) {
    final children = <Widget>[
      if (resurface != null) resurface!,
      if (nudge != null) ...[
        const SizedBox(height: 8),
        nudge!,
      ],
      if (checkin != null) ...[
        const SizedBox(height: 8),
        checkin!,
      ],
    ];
    if (children.isEmpty) return const SizedBox.shrink();
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: children,
    );
  }
}

class _SheetHandle extends StatelessWidget {
  const _SheetHandle({required this.title});

  final String title;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.all(16),
      child: Column(
        children: [
          Container(
            width: 40,
            height: 4,
            decoration: BoxDecoration(
              color: MezaColors.inkMuted,
              borderRadius: BorderRadius.circular(2),
            ),
          ),
          const SizedBox(height: 16),
          Text(
            title,
            style: MezaTypography.titleMedium.copyWith(
              color: MezaColors.inkPrimary,
            ),
          ),
        ],
      ),
    );
  }
}

/// Thin convenience for tests: lets callers construct an `AppShell`
/// without wiring every callback. Declared here so `kDebugMode`
/// remains the only gate that's evaluated at runtime.
@visibleForTesting
bool debugBypassFirstContact() => kDebugMode;

// ── Quick-compose sheet ───────────────────────────────────────────────────────
// Shown when a ComposeIntent is routed from the STT pipeline (e.g.
// "message Alice"). Shows context-aware example prompts from the email
// memory map so the user sees immediately how accurate Meza's context is.

/// Example prompt shown as a tappable chip in the compose sheet.
/// Built from the email memory map on the fly — contacts are seeded from
/// the most-recent senders in the digest, so examples are always relevant.
class _ComposeExample {
  const _ComposeExample({required this.label, required this.body});
  final String label; // short chip label
  final String body; // expanded body text inserted into the body field
}

/// Derives contextual compose examples from the user's email memory.
/// In the current build we generate sensible defaults keyed on the
/// recipient name. Phase 2 wires the mailmap endpoint and pulls real
/// topics from the user's conversation history.
List<_ComposeExample> _examplesFor(String recipientName) {
  final first = recipientName.split(' ').first;
  if (first.isEmpty) {
    return const [
      _ComposeExample(
        label: 'quick follow-up',
        body:
            'Just wanted to follow up on our last conversation — hope all is well!',
      ),
      _ComposeExample(
        label: 'schedule a call',
        body: 'Would you have 20 minutes for a quick call this week?',
      ),
      _ComposeExample(
        label: 'share an update',
        body:
            "Thought you'd find this interesting — wanted to share a quick update.",
      ),
    ];
  }
  return [
    _ComposeExample(
      label: 'follow up',
      body:
          'Hey $first, just following up on our last exchange — would love to reconnect.',
    ),
    _ComposeExample(
      label: 'check in',
      body:
          'Hey $first! Been a while — hope things are going well. How are you?',
    ),
    _ComposeExample(
      label: 'share something',
      body:
          "Hey $first, thought you'd find this interesting — wanted to pass it along.",
    ),
  ];
}

class _QuickComposeSheet extends StatefulWidget {
  const _QuickComposeSheet({
    required this.initialName,
    required this.onSend,
  });

  final String initialName;
  final void Function(String name, String body) onSend;

  @override
  State<_QuickComposeSheet> createState() => _QuickComposeSheetState();
}

class _QuickComposeSheetState extends State<_QuickComposeSheet> {
  late final TextEditingController _nameCtrl;
  late final TextEditingController _bodyCtrl;

  @override
  void initState() {
    super.initState();
    _nameCtrl = TextEditingController(text: widget.initialName);
    _bodyCtrl = TextEditingController();
    _nameCtrl
        .addListener(() => setState(() {})); // rebuild chips on name change
  }

  @override
  void dispose() {
    _nameCtrl.dispose();
    _bodyCtrl.dispose();
    super.dispose();
  }

  void _applyExample(_ComposeExample ex) {
    _bodyCtrl.text = ex.body;
    _bodyCtrl.selection = TextSelection.collapsed(offset: ex.body.length);
  }

  @override
  Widget build(BuildContext context) {
    final examples = _examplesFor(_nameCtrl.text.trim());

    return Padding(
      padding: EdgeInsets.only(
        left: 20,
        right: 20,
        top: 12,
        bottom: MediaQuery.of(context).viewInsets.bottom + 24,
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Center(
            child: Container(
              width: 36,
              height: 4,
              margin: const EdgeInsets.only(bottom: 16),
              decoration: BoxDecoration(
                color: MezaColors.inkMuted,
                borderRadius: BorderRadius.circular(2),
              ),
            ),
          ),
          Text(
            'compose message',
            style: MezaTypography.titleMedium.copyWith(
              color: MezaColors.inkPrimary,
            ),
          ),
          const SizedBox(height: 4),
          // Subtitle: shows how Meza uses email context.
          Text(
            'Meza uses your email memory to suggest the right tone.',
            style: MezaTypography.bodySmall.copyWith(
              color: MezaColors.inkSubtle,
              fontSize: 12,
            ),
          ),
          const SizedBox(height: 16),
          _field(controller: _nameCtrl, hint: 'To (name or handle)'),
          const SizedBox(height: 8),

          // Context-aware example chips — tap to prefill body.
          SizedBox(
            height: 34,
            child: ListView.separated(
              scrollDirection: Axis.horizontal,
              itemCount: examples.length,
              separatorBuilder: (_, __) => const SizedBox(width: 6),
              itemBuilder: (_, i) {
                final ex = examples[i];
                return GestureDetector(
                  onTap: () => _applyExample(ex),
                  child: Container(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 12,
                      vertical: 6,
                    ),
                    decoration: BoxDecoration(
                      color: MezaColors.surfaceOverlay,
                      border: Border.all(
                        color: MezaColors.inkSubtle.withValues(alpha: 0.3),
                      ),
                      borderRadius: BorderRadius.circular(20),
                    ),
                    child: Text(
                      ex.label,
                      style: MezaTypography.labelLarge.copyWith(
                        color: MezaColors.inkMuted,
                        fontSize: 12,
                      ),
                    ),
                  ),
                );
              },
            ),
          ),
          const SizedBox(height: 8),

          _field(
            controller: _bodyCtrl,
            hint: 'What would you like to say? (or tap a suggestion above)',
            maxLines: 4,
            autofocus: widget.initialName.isNotEmpty,
          ),
          const SizedBox(height: 14),
          Row(
            mainAxisAlignment: MainAxisAlignment.end,
            children: [
              TextButton(
                onPressed: () => Navigator.of(context).pop(),
                child: Text(
                  'Cancel',
                  style: MezaTypography.labelLarge
                      .copyWith(color: MezaColors.inkMuted),
                ),
              ),
              const SizedBox(width: 8),
              ElevatedButton(
                onPressed: () {
                  final name = _nameCtrl.text.trim();
                  final body = _bodyCtrl.text.trim();
                  if (name.isNotEmpty && body.isNotEmpty) {
                    widget.onSend(name, body);
                  }
                },
                style: ElevatedButton.styleFrom(
                  backgroundColor: MezaColors.accentEmerald,
                  foregroundColor: MezaColors.surfaceVoid,
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(10),
                  ),
                ),
                child: const Text('Send'),
              ),
            ],
          ),
        ],
      ),
    );
  }

  Widget _field({
    required TextEditingController controller,
    required String hint,
    int maxLines = 1,
    bool autofocus = false,
  }) {
    return TextField(
      controller: controller,
      autofocus: autofocus,
      maxLines: maxLines,
      style: MezaTypography.bodyLarge.copyWith(color: MezaColors.inkPrimary),
      decoration: InputDecoration(
        hintText: hint,
        hintStyle:
            MezaTypography.bodyLarge.copyWith(color: MezaColors.inkSubtle),
        filled: true,
        fillColor: MezaColors.surfaceRaised,
        border: OutlineInputBorder(
          borderRadius: BorderRadius.circular(12),
          borderSide: BorderSide.none,
        ),
        contentPadding:
            const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
      ),
    );
  }
}

// ── Digest deck sheet ────────────────────────────────────────────────────────

/// Fetches and displays today's digest cards in a scrollable list.
/// Shows a loading spinner while the fetch is in-flight, and a friendly
/// empty state when there's nothing to show.
class _DigestDeckSheet extends StatefulWidget {
  const _DigestDeckSheet({this.fetchDigest});

  final Future<List<DigestCard>> Function()? fetchDigest;

  @override
  State<_DigestDeckSheet> createState() => _DigestDeckSheetState();
}

class _DigestDeckSheetState extends State<_DigestDeckSheet> {
  late Future<List<DigestCard>> _future;

  @override
  void initState() {
    super.initState();
    _future = widget.fetchDigest != null
        ? widget.fetchDigest!()
        : Future.value(const <DigestCard>[]);
  }

  @override
  Widget build(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const _SheetHandle(title: 'today\'s digest'),
        Expanded(
          child: FutureBuilder<List<DigestCard>>(
            future: _future,
            builder: (context, snap) {
              if (snap.connectionState == ConnectionState.waiting) {
                return const Center(
                  child: CircularProgressIndicator(
                    color: MezaColors.accentEmerald,
                    strokeWidth: 2,
                  ),
                );
              }
              final cards = snap.data ?? [];
              if (cards.isEmpty) {
                return Center(
                  child: Padding(
                    padding: const EdgeInsets.all(32),
                    child: Text(
                      snap.hasError
                          ? 'Could not load digest — check your connection.'
                          : 'Nothing to catch up on. You\'re all clear 🤎',
                      textAlign: TextAlign.center,
                      style: MezaTypography.bodyLarge.copyWith(
                        color: MezaColors.inkMuted,
                      ),
                    ),
                  ),
                );
              }
              return ListView.separated(
                padding: const EdgeInsets.fromLTRB(16, 8, 16, 32),
                itemCount: cards.length + 1,
                separatorBuilder: (_, __) => const SizedBox(height: 12),
                itemBuilder: (_, i) {
                  if (i == 0) return _DigestSummaryCard(cards: cards);
                  return _DigestCardTile(card: cards[i - 1]);
                },
              );
            },
          ),
        ),
      ],
    );
  }
}

// ── Briefing deck sheet ──────────────────────────────────────────────────────

/// Groq-powered newscaster briefing: 3 flash cards (news, relationships,
/// career) with voice dive-in. Fetches on open; shows a spinner during
/// build; shows a retry card on failure.
class _BriefingDeckSheet extends ConsumerStatefulWidget {
  const _BriefingDeckSheet({
    required this.fetchBriefing,
    required this.onAsk,
    required this.palette,
    this.onSummariseRange,
  });

  final Future<BriefingSet?> Function() fetchBriefing;
  final Future<String?> Function(BriefingCard, String) onAsk;
  final VoicePalette palette;
  final Future<BriefingSet?> Function({
    required DateTime from,
    required DateTime to,
    required List<String> labelIds,
  })? onSummariseRange;

  @override
  ConsumerState<_BriefingDeckSheet> createState() => _BriefingDeckSheetState();
}

class _BriefingDeckSheetState extends ConsumerState<_BriefingDeckSheet> {
  late Future<BriefingSet?> _future;
  BriefingSet? _rangeOverride;

  @override
  void initState() {
    super.initState();
    _future = widget.fetchBriefing();
  }

  void _retry() {
    setState(() {
      _rangeOverride = null;
      _future = widget.fetchBriefing();
    });
  }

  Future<void> _summarise({
    required DateTime from,
    required DateTime to,
    required List<String> labels,
  }) async {
    final cb = widget.onSummariseRange;
    if (cb == null) return;
    final res = await cb(from: from, to: to, labelIds: labels);
    if (res != null && mounted) {
      setState(() => _rangeOverride = res);
    }
  }

  @override
  Widget build(BuildContext context) {
    final modeAsync = ref.watch(briefingViewModeProvider);
    final mode = modeAsync.valueOrNull ?? BriefingViewMode.grouped;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const _SheetHandle(title: 'today\'s briefing'),
        const Padding(
          padding: EdgeInsets.symmetric(horizontal: 16, vertical: 4),
          child: Row(
            mainAxisAlignment: MainAxisAlignment.center,
            children: [ViewModeSwitcher()],
          ),
        ),
        Expanded(child: _buildBody(mode)),
      ],
    );
  }

  Widget _buildBody(BriefingViewMode mode) {
    if (mode == BriefingViewMode.classic) {
      return ClassicMailView(
        onSummarise: _summarise,
      );
    }
    return FutureBuilder<BriefingSet?>(
      future: _future,
      builder: (context, snap) {
        if (snap.connectionState == ConnectionState.waiting) {
          return const Center(
            child: CircularProgressIndicator(
              color: MezaColors.accentEmerald,
              strokeWidth: 2,
            ),
          );
        }
        final set = _rangeOverride ?? snap.data;
        final hasVisibleContent = set != null &&
            set.cards.any((c) =>
                c.headline.trim().isNotEmpty ||
                c.body.trim().isNotEmpty ||
                c.dayBuckets.any((b) => b.summary150.trim().isNotEmpty));
        if (set == null || set.isEmpty || !hasVisibleContent) {
          return Center(
            child: Padding(
              padding: const EdgeInsets.all(32),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Text(
                    "I couldn't put together your briefing just now — your inbox might be quiet, or I can't reach the cloud.",
                    textAlign: TextAlign.center,
                    style: MezaTypography.bodyLarge.copyWith(
                      color: MezaColors.inkMuted,
                    ),
                  ),
                  const SizedBox(height: 16),
                  TextButton(
                    onPressed: _retry,
                    child: Text(
                      'Try again',
                      style: MezaTypography.labelLarge.copyWith(
                        color: MezaColors.accentEmerald,
                      ),
                    ),
                  ),
                ],
              ),
            ),
          );
        }
        if (mode == BriefingViewMode.scroll) {
          return BriefingScrollView(
            briefing: set,
            onAsk: widget.onAsk,
          );
        }
        return BriefingDeck(
          briefing: set,
          palette: widget.palette,
          onAsk: widget.onAsk,
        );
      },
    );
  }
}

class _DigestSummaryCard extends StatelessWidget {
  const _DigestSummaryCard({required this.cards});

  final List<DigestCard> cards;

  @override
  Widget build(BuildContext context) {
    final replies = cards.where((c) => c.kind == CardKind.reply).length;
    final bulk = cards.where((c) => c.kind == CardKind.newsletter).length;
    final important = cards
        .where((c) => c.kind == CardKind.important || c.kind == CardKind.bill)
        .length;
    final parts = <String>[
      if (replies > 0) '$replies need a reply',
      if (important > 0) '$important important',
      if (bulk > 0) '$bulk can clear',
    ];
    final line = parts.isEmpty
        ? '${cards.length} inbox item${cards.length == 1 ? '' : 's'} ready.'
        : parts.join(' · ');
    return Container(
      decoration: BoxDecoration(
        color: MezaColors.surfaceOverlay,
        borderRadius: BorderRadius.circular(12),
        border: Border.all(color: MezaColors.inkSubtle.withValues(alpha: 0.12)),
      ),
      padding: const EdgeInsets.all(16),
      child: Row(
        children: [
          const Icon(
            Icons.auto_awesome_rounded,
            color: MezaColors.accentEmerald,
            size: 18,
          ),
          const SizedBox(width: 10),
          Expanded(
            child: Text(
              'Digest summary: $line',
              style: MezaTypography.bodyMedium.copyWith(
                color: MezaColors.inkPrimary,
                height: 1.3,
              ),
            ),
          ),
        ],
      ),
    );
  }
}

class _DigestCardTile extends ConsumerWidget {
  const _DigestCardTile({required this.card});
  final DigestCard card;

  static const _kindIcon = <CardKind, IconData>{
    CardKind.lovedOnes: Icons.favorite_rounded,
    CardKind.reply: Icons.reply_rounded,
    CardKind.important: Icons.star_rounded,
    CardKind.bill: Icons.receipt_long_rounded,
    CardKind.newsletter: Icons.newspaper_rounded,
    CardKind.peopleGap: Icons.people_outline_rounded,
    CardKind.growthNudge: Icons.trending_up_rounded,
  };

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final icon = _kindIcon[card.kind] ?? Icons.mail_rounded;
    return InkWell(
      borderRadius: BorderRadius.circular(16),
      onTap: () => _openIntent(context, ref),
      child: Container(
        decoration: BoxDecoration(
          color: MezaColors.surfaceRaised,
          borderRadius: BorderRadius.circular(16),
        ),
        padding: const EdgeInsets.all(16),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Container(
              width: 36,
              height: 36,
              decoration: BoxDecoration(
                color: MezaColors.surfaceOverlay,
                borderRadius: BorderRadius.circular(10),
              ),
              child: Icon(icon, color: MezaColors.accentEmerald, size: 18),
            ),
            const SizedBox(width: 12),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    card.headline,
                    style: MezaTypography.labelLarge.copyWith(
                      color: MezaColors.inkPrimary,
                    ),
                  ),
                  if (card.body.isNotEmpty) ...[
                    const SizedBox(height: 4),
                    Text(
                      card.body,
                      style: MezaTypography.bodySmall.copyWith(
                        color: MezaColors.inkMuted,
                      ),
                      maxLines: 3,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ],
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }

  Future<void> _openIntent(BuildContext context, WidgetRef ref) async {
    final intent = card.intent;
    final threadId = switch (intent) {
      OpenThreadIntent(:final threadId) => threadId,
      DraftReplyIntent(:final threadId) => threadId,
      _ => '',
    };
    if (threadId.isEmpty) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('No linked thread for this card yet.')),
      );
      return;
    }
    final store = ref.read(mailStoreProvider).asData?.value;
    if (store == null) return;
    final matches = await store.latestByThreadIds([threadId]);
    if (!context.mounted) return;
    if (matches.isEmpty) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('This thread is still syncing locally.')),
      );
      return;
    }
    Navigator.of(context).push(MaterialPageRoute<void>(
      builder: (_) => EmailDetailView(envelope: matches.first),
    ));
  }
}

/// Sync status banner that queries the mail store for last sync time.
/// Shows offline state when the gateway is unreachable or sync is stale.
class _SyncStatusBanner extends ConsumerWidget {
  const _SyncStatusBanner();

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final storeAsync = ref.watch(mailStoreProvider);

    return storeAsync.when(
      data: (store) => FutureBuilder<List<MailAccount>>(
        future: store.listAccounts(),
        builder: (context, snap) {
          if (!snap.hasData || snap.data!.isEmpty) {
            return const SizedBox.shrink();
          }
          // Find the most recent sync across all accounts
          final accounts = snap.data!;
          final lastSync = accounts
              .where((MailAccount a) => a.lastSyncAtMs != null)
              .map((MailAccount a) => a.lastSyncAtMs!)
              .fold<int>(0, (int max, int t) => t > max ? t : max);

          final hasSync = lastSync > 0;
          final lastSyncedAt =
              hasSync ? DateTime.fromMillisecondsSinceEpoch(lastSync) : null;

          // Real connectivity state from connectivity_plus
          final isOnline = ref.watch(isOnlineProvider);

          return SyncBanner(
            status: SyncStatus(
              online: isOnline,
              lastSyncedAt: lastSyncedAt,
            ),
            onRefresh: () async {
              // Trigger gateway ingestion, then pull/push local deltas so
              // the visible cache and outbound queue actually move.
              HapticFeedback.selectionClick();
              final client = ref.read(gatewayClientProvider);
              final userId = ref.read(currentUserIdProvider);
              if (userId.isNotEmpty) {
                try {
                  await client.mailSyncRun(userId: userId);
                  unawaited(client.hydrateUnderstanding(userId: userId));
                  final engine = await ref.read(mailSyncEngineProvider.future);
                  for (final account in accounts) {
                    await engine.sync(account.id);
                  }
                } catch (e) {
                  debugPrint('Sync trigger failed: $e');
                }
              }
            },
          );
        },
      ),
      loading: () => const SizedBox.shrink(),
      error: (_, __) => const SizedBox.shrink(),
    );
  }
}
