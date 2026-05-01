import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../api/dto.dart';
import '../api/providers.dart';
import '../briefings/briefing_deck.dart';
import '../briefings/briefing_model.dart';
import '../briefings/briefing_scroll_view.dart';
import '../briefings/classic_mail_view.dart';
import '../briefings/sync_banner.dart';
import '../mail/mail_store.dart';
import '../briefings/view_mode.dart';
import '../briefings/view_mode_switcher.dart';
import '../checkin/daily_checkin.dart';
import '../companion/companion_view.dart';
import '../design/tokens.dart';
import '../digest/digest_model.dart';
import '../intent/intent_model.dart';
import '../intent/intent_router.dart';
import '../memory/memory_timeline.dart';
import '../memory/resurface_card.dart';
import '../outreach/draft_composer.dart';
import '../outreach/nudge_banner.dart';
import '../outreach/outreach_history.dart';
import '../recovery/recovery_setup.dart';
import '../tts/meza_tts.dart';
import '../tts/tts_warning_chip.dart';
import 'failure_banner.dart';
import 'settings_screen.dart';
import 'web_install_banner.dart';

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
        ? "I'm here. Hold the mic button and just speak."
        : "I'm here, ${name.split(' ').first}. Hold the mic and just speak.";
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
      onSearch: _openSearch,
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

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      body: SafeArea(
        bottom: false, // WebInstallBanner handles its own SafeArea bottom
        child: Column(
          children: [
            // Sync status banner — shows offline state or stale sync.
            const _SyncStatusBanner(),
            // Main interactive surface — companion view + overlaid chrome.
            Expanded(
              child: Stack(
                children: [
                  // Base: companion view (avatar + captions + privacy light).
                  Positioned.fill(
                    child: CompanionView(
                      voicePalette: widget.voicePalette,
                      initialPrivacy: widget.privacy,
                      onTextSubmit: widget.onTurnSubmitted,
                      onIntent: _onIntent,
                    ),
                  ),

                  // Top bar: actions + memory timeline entry point.
                  Positioned(
                    top: 12,
                    right: 20,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        const TtsWarningChip(),
                        const SizedBox(width: 8),
                        _CircleAction(
                          icon: Icons.history,
                          tooltip: 'memories',
                          onTap: _openMemoryTimeline,
                        ),
                        const SizedBox(width: 8),
                        _CircleAction(
                          icon: Icons.outbox_outlined,
                          tooltip: 'outreach',
                          onTap: _openOutreachHistory,
                        ),
                        const SizedBox(width: 8),
                        _CircleAction(
                          icon: Icons.settings_outlined,
                          tooltip: 'settings',
                          onTap: _openSettings,
                        ),
                      ],
                    ),
                  ),

                  // Check-in opener + nudge banner + resurface live stacked
                  // at top-center. Only one is visible at a time per the
                  // emergent-scheduler contract.
                  Positioned(
                    top: 56,
                    left: 20,
                    right: 20,
                    child: _TopStack(
                      checkin: widget.checkinPlan == null
                          ? null
                          : DailyCheckin(
                              plan: widget.checkinPlan!,
                              handle: widget.userHandle,
                              timeOfDayPhrase: widget.checkinTimeOfDayPhrase,
                              nudgePhrase: _renderNudge(
                                widget.nudge,
                                widget.nudgeHandle,
                              ),
                              onMicOpen: widget.onCheckinMicOpen ?? () {},
                            ),
                      nudge: widget.nudge == null
                          ? null
                          : NudgeBanner(
                              nudge: widget.nudge!,
                              handle: widget.nudgeHandle,
                              onDraft: () => widget.onNudgeAccept
                                  ?.call(widget.nudge!, widget.nudgeHandle),
                              onDismiss: widget.onNudgeDismiss ?? () {},
                            ),
                      resurface: widget.resurface == null
                          ? null
                          : ResurfaceCard(
                              memoryPlaintext: widget.resurface!.bodyPlaintext,
                              handle: widget.resurfaceHandle,
                              onLinger: widget.onResurfaceLinger ?? () {},
                              onDismiss: widget.onResurfaceDismiss ?? () {},
                            ),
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

            // Persistent "install the app" reminder — web only, no-op on native.
            const WebInstallBanner(),
          ],
        ),
      ),
    );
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
            _SheetHandle(title: 'memories'),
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
            _SheetHandle(title: 'outreach'),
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
        onRecoverySetupSubmit: widget.onRecoverySetupSubmit,
      ),
    ));
  }
}

// Small internal widgets ---------------------------------------------------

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
  final String label;  // short chip label
  final String body;   // expanded body text inserted into the body field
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
        body: "Just wanted to follow up on our last conversation — hope all is well!",
      ),
      _ComposeExample(
        label: 'schedule a call',
        body: "Would you have 20 minutes for a quick call this week?",
      ),
      _ComposeExample(
        label: 'share an update',
        body: "Thought you'd find this interesting — wanted to share a quick update.",
      ),
    ];
  }
  return [
    _ComposeExample(
      label: 'follow up',
      body: "Hey $first, just following up on our last exchange — would love to reconnect.",
    ),
    _ComposeExample(
      label: 'check in',
      body: "Hey $first! Been a while — hope things are going well. How are you?",
    ),
    _ComposeExample(
      label: 'share something',
      body: "Hey $first, thought you'd find this interesting — wanted to pass it along.",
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
    _nameCtrl.addListener(() => setState(() {})); // rebuild chips on name change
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
        left: 20, right: 20, top: 12,
        bottom: MediaQuery.of(context).viewInsets.bottom + 24,
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Center(
            child: Container(
              width: 36, height: 4,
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
                      horizontal: 12, vertical: 6,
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
                itemCount: cards.length,
                separatorBuilder: (_, __) => const SizedBox(height: 12),
                itemBuilder: (_, i) => _DigestCardTile(card: cards[i]),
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
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 4),
          child: Row(
            mainAxisAlignment: MainAxisAlignment.center,
            children: const [ViewModeSwitcher()],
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
        if (set == null || set.isEmpty) {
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

class _DigestCardTile extends StatelessWidget {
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
  Widget build(BuildContext context) {
    final icon = _kindIcon[card.kind] ?? Icons.mail_rounded;
    return Container(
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
    );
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
          final lastSyncedAt = hasSync
              ? DateTime.fromMillisecondsSinceEpoch(lastSync)
              : null;

          // Real connectivity state from connectivity_plus
          final isOnline = ref.watch(isOnlineProvider);

          return SyncBanner(
            status: SyncStatus(
              online: isOnline,
              lastSyncedAt: lastSyncedAt,
            ),
            onRefresh: () async {
              // Trigger sync for all accounts via gateway
              HapticFeedback.selectionClick();
              final client = ref.read(gatewayClientProvider);
              final userId = ref.read(currentUserIdProvider);
              if (userId.isNotEmpty) {
                try {
                  await client.mailSyncRun(userId: userId);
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
