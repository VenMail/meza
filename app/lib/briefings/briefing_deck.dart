// Briefing flash-card deck with voice dive-in.
//
// UX contract (from docs/11-ui-ux-brief.md, adapted for briefings):
//
//   • Card 1/3: News. Card 2/3: Relationships. Card 3/3: Career.
//   • Horizontal swipe / arrow taps → next card.
//   • Long-press a card → Meza reads the spoken_line via MezaTts.
//   • Hold the green "ask" button → STT captures a question; answer is
//     fetched from /v1/briefings/ask and spoken back.
//   • Three dive-in prompt chips shown per card — tap to ask without
//     using voice.
//
// This deck is a *listen-first* surface: we expect users to trigger it
// in the morning and talk back to each card.

import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../api/providers.dart';
import '../companion/meza_character.dart';
import '../design/tokens.dart';
import '../mail/mail_store.dart';
import '../stt/rt_stt_client.dart';
import '../tts/meza_tts.dart';
import 'briefing_model.dart';
import 'email_detail_view.dart';
import 'email_exploration_view.dart';

typedef AskAboutCardCallback = Future<String?> Function(
  BriefingCard card,
  String question,
);

class BriefingDeck extends ConsumerStatefulWidget {
  const BriefingDeck({
    super.key,
    required this.briefing,
    required this.palette,
    required this.onAsk,
    this.autoSpeakIntro = true,
  });

  final BriefingSet briefing;
  final VoicePalette palette;
  final AskAboutCardCallback onAsk;

  /// When true (default), Meza speaks the spoken_intro as soon as the
  /// deck mounts — matches the "newscaster opens with a cold read" feel.
  final bool autoSpeakIntro;

  @override
  ConsumerState<BriefingDeck> createState() => _BriefingDeckState();
}

class _BriefingDeckState extends ConsumerState<BriefingDeck> {
  int _index = 0;
  bool _isAsking = false;
  bool _isTranscribing = false;
  bool _isSpeaking = false;
  String? _lastAnswer;
  String? _lastError;

  // Voice dive-in plumbing — realtime relay. One client per question;
  // disposed after each final. The WebSocket session identity makes
  // stale-callback tracking implicit (closing the socket drops any
  // late frames), but we still keep a monotonic guard for the UI side.
  RtSttClient? _stt;
  StreamSubscription<SttEvent>? _sttSub;
  String _pendingTranscript = '';

  int _askSession = 0;
  int _speakToken = 0;

  @override
  void initState() {
    super.initState();
    if (widget.autoSpeakIntro && widget.briefing.spokenIntro.isNotEmpty) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        _speak(widget.briefing.spokenIntro);
      });
    }
  }

  @override
  void dispose() {
    _sttSub?.cancel();
    _stt?.dispose();
    final tts = ref.read(mezaTtsProvider).valueOrNull;
    tts?.stop();
    super.dispose();
  }

  // ── Voice dive-in ────────────────────────────────────────────────

  Future<void> _startListening() async {
    if (_isAsking || _isTranscribing) return;
    _speakToken++;
    final session = ++_askSession;

    // Silence any in-flight TTS so it doesn't bleed into the mic.
    if (_isSpeaking) {
      final tts = ref.read(mezaTtsProvider).valueOrNull;
      await tts?.stop();
    }

    if (!mounted || session != _askSession) return;
    setState(() {
      _isAsking = true;
      _isSpeaking = false;
      _lastError = null;
    });
    HapticFeedback.selectionClick();

    _pendingTranscript = '';
    final base = ref.read(gatewayBaseUrlProvider);
    _stt = RtSttClient(gatewayBaseUrl: base);
    _sttSub = _stt!.events.listen((ev) {
      if (session != _askSession) return;
      switch (ev.kind) {
        case SttEventKind.partial:
        case SttEventKind.finalResult:
          _pendingTranscript = ev.text;
        case SttEventKind.error:
          if (mounted) {
            setState(() {
              _isAsking = false;
              _isTranscribing = false;
              _lastError = "I couldn't open the mic. "
                  'Check permissions and try again.';
            });
          }
        case SttEventKind.ready:
        case SttEventKind.closed:
          break;
      }
    });
    await _stt!.start();
  }

  Future<void> _stopListening() async {
    if (!_isAsking) return;
    final session = _askSession;
    setState(() {
      _isAsking = false;
      _isTranscribing = true;
    });
    try {
      await _stt?.stop();
    } catch (_) {}
    // Give the relay up to 1.8s to flush a final frame.
    await Future<void>.delayed(const Duration(milliseconds: 1800));
    if (!mounted) return;
    await _sttSub?.cancel();
    _sttSub = null;
    await _stt?.dispose();
    _stt = null;
    if (session != _askSession) {
      setState(() => _isTranscribing = false);
      return;
    }
    setState(() => _isTranscribing = false);
    final transcript = _pendingTranscript.trim();
    if (transcript.isEmpty) {
      setState(() {
        _lastError =
            "I didn't quite catch that. Try holding the button a touch longer.";
      });
      return;
    }
    await _onVoiceQuestion(transcript, session);
  }

  Future<void> _cancelListening() async {
    if (!_isAsking && !_isTranscribing) return;
    _askSession++;
    try {
      await _stt?.cancel();
    } catch (_) {}
    await _sttSub?.cancel();
    _sttSub = null;
    await _stt?.dispose();
    _stt = null;
    if (mounted) {
      setState(() {
        _isAsking = false;
        _isTranscribing = false;
      });
    }
  }

  Future<void> _onVoiceQuestion(String transcript, int session) async {
    if (!mounted) return;
    // Drop stale callbacks (cancelled / restarted since recording began).
    if (session != _askSession) return;
    setState(() {
      _isAsking = false;
      _isTranscribing = false;
    });
    final question = transcript.trim();
    if (question.isEmpty) return;
    await _askAndSpeak(question);
  }

  Future<void> _askAndSpeak(String question) async {
    // Tapping a prompt chip mid-speech should interrupt Meza cleanly.
    _speakToken++;
    if (_isSpeaking) {
      final tts = ref.read(mezaTtsProvider).valueOrNull;
      await tts?.stop();
    }
    final card = widget.briefing.cards[_index];
    final cardId = card.id;
    setState(() {
      _isSpeaking = true;
      _lastAnswer = null;
      _lastError = null;
    });

    final answer = await widget.onAsk(card, question);
    if (!mounted) return;
    // If the user advanced to a different card while waiting, drop the
    // stale answer — it would be confusing to speak an answer about a
    // card no longer on screen.
    if (widget.briefing.cards[_index].id != cardId) {
      setState(() => _isSpeaking = false);
      return;
    }
    if (answer == null || answer.trim().isEmpty) {
      setState(() {
        _isSpeaking = false;
        _lastError = "I couldn't pull that one up — try again in a moment.";
      });
      return;
    }
    setState(() => _lastAnswer = answer);
    await _speak(answer);
    if (mounted) setState(() => _isSpeaking = false);
  }

  Future<void> _speak(String text) async {
    if (text.isEmpty) return;
    // The user might start speaking / advance mid-utterance — we mark
    // this call with a token and only commit to `_isSpeaking = false`
    // when the token matches.
    final token = ++_speakToken;
    final tts = ref.read(mezaTtsProvider).valueOrNull;
    if (tts == null) return;
    await tts.speak(text);
    if (token != _speakToken) return;
  }

  // ── Build ────────────────────────────────────────────────────────

  @override
  Widget build(BuildContext context) {
    if (widget.briefing.isEmpty) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.all(32),
          child: Text(
            "Nothing to brief today. You're all clear 🤎",
            textAlign: TextAlign.center,
            style:
                MezaTypography.bodyLarge.copyWith(color: MezaColors.inkMuted),
          ),
        ),
      );
    }

    final card = widget.briefing.cards[_index];
    final total = widget.briefing.cards.length;

    return Padding(
      padding: const EdgeInsets.fromLTRB(20, 4, 20, 16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _DeckHeader(index: _index, total: total, category: card.category),
          if (widget.briefing.spokenIntro.trim().isNotEmpty) ...[
            const SizedBox(height: 10),
            _SpokenIntroCard(text: widget.briefing.spokenIntro),
          ],
          const SizedBox(height: 12),
          Expanded(
            child: GestureDetector(
              onHorizontalDragEnd: (d) {
                final v = d.primaryVelocity ?? 0;
                if (v < -250) {
                  _advance(forward: true);
                } else if (v > 250) {
                  _advance(forward: false);
                }
              },
              onTap: () => _speak(
                card.spokenLine.trim().isNotEmpty
                    ? card.spokenLine
                    : card.screenLine,
              ),
              onLongPress: () => _speak(card.spokenLine),
              child: AnimatedSwitcher(
                duration: const Duration(milliseconds: 240),
                switchInCurve: Curves.easeOutCubic,
                child: _CardFace(
                  key: ValueKey(card.id),
                  card: card,
                  palette: widget.palette,
                  onPromptTap: _askAndSpeak,
                ),
              ),
            ),
          ),
          const SizedBox(height: 12),
          _AnswerBubble(answer: _lastAnswer, error: _lastError),
          const SizedBox(height: 12),
          _AskBar(
            isAsking: _isAsking,
            isTranscribing: _isTranscribing,
            isSpeaking: _isSpeaking,
            palette: widget.palette,
            onStart: _startListening,
            onStop: _stopListening,
            onCancel: _cancelListening,
            onPrev: _index > 0 ? () => _advance(forward: false) : null,
            onNext: _index < total - 1 ? () => _advance(forward: true) : null,
          ),
        ],
      ),
    );
  }

  void _advance({required bool forward}) {
    HapticFeedback.selectionClick();
    final total = widget.briefing.cards.length;
    final nextIndex = forward
        ? (_index + 1).clamp(0, total - 1)
        : (_index - 1).clamp(0, total - 1);
    if (nextIndex == _index) return;

    // Cancel any in-flight TTS so the new card's intro doesn't overlap.
    if (_isSpeaking) {
      final tts = ref.read(mezaTtsProvider).valueOrNull;
      tts?.stop();
    }

    // Invalidate any pending delayed-speak from a prior advance.
    final token = ++_speakToken;

    setState(() {
      _index = nextIndex;
      _lastAnswer = null;
      _lastError = null;
      _isSpeaking = false;
    });

    // Read the new card's spoken_line after a brief settle. The token
    // check ensures rapid prev/next taps don't stack overlapping calls.
    Future<void>.delayed(const Duration(milliseconds: 250), () {
      if (!mounted) return;
      if (token != _speakToken) return;
      if (_isAsking || _isTranscribing || _isSpeaking) return;
      _speak(widget.briefing.cards[_index].spokenLine);
    });
  }
}

// ── Card face ──────────────────────────────────────────────────────

class _SpokenIntroCard extends StatelessWidget {
  const _SpokenIntroCard({required this.text});

  final String text;

  @override
  Widget build(BuildContext context) {
    return Container(
      decoration: BoxDecoration(
        color: MezaColors.surfaceOverlay,
        borderRadius: BorderRadius.circular(12),
        border: Border.all(
          color: MezaColors.inkSubtle.withValues(alpha: 0.12),
        ),
      ),
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
      child: Text(
        text,
        maxLines: 3,
        overflow: TextOverflow.ellipsis,
        style: MezaTypography.bodyMedium.copyWith(
          color: MezaColors.inkPrimary.withValues(alpha: 0.88),
          height: 1.32,
        ),
      ),
    );
  }
}

class _CardFace extends StatelessWidget {
  const _CardFace({
    super.key,
    required this.card,
    required this.palette,
    required this.onPromptTap,
  });

  final BriefingCard card;
  final VoicePalette palette;
  final ValueChanged<String> onPromptTap;

  @override
  Widget build(BuildContext context) {
    final primarySummary = card.primarySummary;
    return Container(
      decoration: BoxDecoration(
        gradient: LinearGradient(
          begin: Alignment.topLeft,
          end: Alignment.bottomRight,
          colors: [
            palette.primary.withValues(alpha: 0.12),
            MezaColors.surfaceRaised,
            MezaColors.surfaceOverlay.withValues(alpha: 0.82),
          ],
          stops: const [0.0, 0.46, 1.0],
        ),
        borderRadius: BorderRadius.circular(24),
        border: Border.all(
          color: palette.primary.withValues(alpha: 0.22),
        ),
        boxShadow: [
          BoxShadow(
            color: palette.primary.withValues(alpha: 0.10),
            blurRadius: 32,
            offset: const Offset(0, 18),
          ),
          BoxShadow(
            color: Colors.black.withValues(alpha: 0.26),
            blurRadius: 44,
            offset: const Offset(0, 22),
          ),
        ],
      ),
      padding: const EdgeInsets.all(20),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              MezaCharacter(
                palette: palette,
                mood: card.mood,
                size: 56,
              ),
              const SizedBox(width: 12),
              Expanded(
                child: _CategoryTag(category: card.category, palette: palette),
              ),
            ],
          ),
          const SizedBox(height: 10),
          Expanded(
            child: SingleChildScrollView(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  if (primarySummary.isNotEmpty)
                    _PrimaryBriefingSummary(
                      text: primarySummary,
                      palette: palette,
                    ),
                  if (card.headline.trim().isNotEmpty) ...[
                    const SizedBox(height: 16),
                    Text(
                      card.headline,
                      style: MezaTypography.titleMedium.copyWith(
                        color: MezaColors.inkPrimary,
                        height: 1.2,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                  ],
                  const SizedBox(height: 14),
                  _BucketSummary(card: card, palette: palette),
                ],
              ),
            ),
          ),
          const SizedBox(height: 12),
          if (card.evidenceEmailIds.isNotEmpty)
            _ExploreEmailsButton(card: card, palette: palette),
          if (card.evidenceEmailIds.isEmpty && _hasReadableContent(card))
            _PromptChip(
              label: 'What is this based on?',
              onTap: () => onPromptTap('What is this based on?'),
            ),
          if (card.diveInPrompts.isNotEmpty) ...[
            const SizedBox(height: 10),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: card.diveInPrompts
                  .map(
                      (p) => _PromptChip(label: p, onTap: () => onPromptTap(p)))
                  .toList(),
            ),
          ],
          if (card.recommendedAction != null) ...[
            const SizedBox(height: 16),
            _RecommendedActionWidget(
              card: card,
              action: card.recommendedAction!,
              palette: palette,
            ),
          ],
        ],
      ),
    );
  }
}

class _PrimaryBriefingSummary extends StatelessWidget {
  const _PrimaryBriefingSummary({required this.text, required this.palette});

  final String text;
  final VoicePalette palette;

  @override
  Widget build(BuildContext context) {
    return Container(
      width: double.infinity,
      padding: const EdgeInsets.fromLTRB(16, 15, 16, 16),
      decoration: BoxDecoration(
        color: MezaColors.surfaceVoid.withValues(alpha: 0.34),
        borderRadius: BorderRadius.circular(18),
        border: Border.all(
          color: palette.primary.withValues(alpha: 0.20),
          width: 0.7,
        ),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(Icons.graphic_eq_rounded, color: palette.primary, size: 16),
              const SizedBox(width: 8),
              Text(
                'Heard first',
                style: MezaTypography.labelSmall.copyWith(
                  color: palette.primary,
                  fontWeight: FontWeight.w700,
                  letterSpacing: 0.5,
                ),
              ),
            ],
          ),
          const SizedBox(height: 9),
          Text(
            text,
            style: MezaTypography.bodyLarge.copyWith(
              color: MezaColors.inkPrimary,
              height: 1.45,
              fontWeight: FontWeight.w600,
            ),
          ),
        ],
      ),
    );
  }
}

bool _hasReadableContent(BriefingCard card) =>
    card.headline.trim().isNotEmpty ||
    card.screenLine.trim().isNotEmpty ||
    card.spokenLine.trim().isNotEmpty;

class _ExploreEmailsButton extends ConsumerWidget {
  const _ExploreEmailsButton({required this.card, required this.palette});
  final BriefingCard card;
  final VoicePalette palette;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final count = card.evidenceEmailIds.length;
    return InkWell(
      borderRadius: BorderRadius.circular(14),
      onTap: () => _openPicker(context, ref),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
        decoration: BoxDecoration(
          color: palette.primary.withValues(alpha: 0.14),
          borderRadius: BorderRadius.circular(14),
          border: Border.all(
            color: palette.primary.withValues(alpha: 0.35),
            width: 0.5,
          ),
        ),
        child: Row(
          children: [
            Icon(Icons.explore, size: 16, color: palette.primary),
            const SizedBox(width: 8),
            Expanded(
              child: Text(
                'Explore $count email${count == 1 ? '' : 's'}',
                style: MezaTypography.labelLarge.copyWith(
                  color: palette.primary,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ),
            Icon(Icons.arrow_forward, size: 16, color: palette.primary),
          ],
        ),
      ),
    );
  }

  Future<void> _openPicker(BuildContext context, WidgetRef ref) async {
    final storeAsync = ref.read(mailStoreProvider);
    final store = storeAsync.asData?.value;
    if (store == null) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Mail cache is still loading')),
      );
      return;
    }
    final envelopes = await store.findByIds(card.evidenceEmailIds);
    if (!context.mounted) return;
    if (envelopes.isEmpty) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Cited mail is not on this device yet')),
      );
      return;
    }
    Navigator.of(context).push(MaterialPageRoute<void>(
      builder: (_) => EmailExplorationView(card: card, envelopes: envelopes),
    ));
  }
}

class _BucketSummary extends StatelessWidget {
  const _BucketSummary({required this.card, required this.palette});

  final BriefingCard card;
  final VoicePalette palette;

  @override
  Widget build(BuildContext context) {
    if (card.dayBuckets.isEmpty) {
      if (card.body.trim().isEmpty ||
          card.body.trim() == card.primarySummary.trim()) {
        return const SizedBox.shrink();
      }
      return Text(
        card.body,
        style: MezaTypography.bodyLarge.copyWith(
          color: MezaColors.inkPrimary.withValues(alpha: 0.86),
          height: 1.45,
        ),
      );
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        for (final bucket in card.dayBuckets.take(3)) ...[
          _BucketHeader(
            category: card.category,
            bucket: bucket,
            palette: palette,
          ),
          const SizedBox(height: 10),
          Text(
            bucket.summary150.isNotEmpty ? bucket.summary150 : card.body,
            style: MezaTypography.bodyLarge.copyWith(
              color: MezaColors.inkPrimary.withValues(alpha: 0.9),
              height: 1.38,
              fontWeight: FontWeight.w600,
            ),
          ),
          const SizedBox(height: 12),
          if (bucket.namedAtoms.isNotEmpty)
            _NamedAtomList(atoms: bucket.namedAtoms),
          if (bucket.groupedAtoms.isNotEmpty) ...[
            const SizedBox(height: 8),
            _GroupedAtomWrap(groups: bucket.groupedAtoms),
          ],
          if (bucket != card.dayBuckets.take(3).last) ...[
            const SizedBox(height: 16),
            Divider(
              height: 1,
              color: MezaColors.inkSubtle.withValues(alpha: 0.14),
            ),
            const SizedBox(height: 16),
          ],
        ],
      ],
    );
  }
}

class _BucketHeader extends StatelessWidget {
  const _BucketHeader({
    required this.category,
    required this.bucket,
    required this.palette,
  });

  final BriefingCategory category;
  final DayBucket bucket;
  final VoicePalette palette;

  @override
  Widget build(BuildContext context) {
    final count = bucket.truncated
        ? '${bucket.mailCountShown} of ${bucket.mailCountTotal}'
        : '${bucket.mailCountTotal}';
    return Wrap(
      spacing: 8,
      runSpacing: 6,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        Text(
          bucket.dayLabel,
          style: MezaTypography.labelLarge.copyWith(
            color: MezaColors.inkPrimary,
            fontWeight: FontWeight.w700,
          ),
        ),
        Container(
          padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 5),
          decoration: BoxDecoration(
            color: palette.primary.withValues(alpha: 0.12),
            borderRadius: BorderRadius.circular(999),
          ),
          child: Text(
            '${category.label} - $count',
            style: MezaTypography.labelSmall.copyWith(
              color: palette.primary,
              fontWeight: FontWeight.w700,
            ),
          ),
        ),
      ],
    );
  }
}

class _NamedAtomList extends StatelessWidget {
  const _NamedAtomList({required this.atoms});
  final List<NamedAtom> atoms;

  @override
  Widget build(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        for (final atom in atoms.take(4))
          Padding(
            padding: const EdgeInsets.only(bottom: 6),
            child: RichText(
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
              text: TextSpan(
                style: MezaTypography.bodyMedium.copyWith(
                  color: MezaColors.inkMuted,
                  height: 1.25,
                ),
                children: [
                  TextSpan(
                    text: atom.contact,
                    style: const TextStyle(
                      color: MezaColors.inkPrimary,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                  TextSpan(text: ' ${atom.atom}'),
                ],
              ),
            ),
          ),
      ],
    );
  }
}

class _GroupedAtomWrap extends StatelessWidget {
  const _GroupedAtomWrap({required this.groups});
  final List<GroupedAtom> groups;

  @override
  Widget build(BuildContext context) {
    return Wrap(
      spacing: 8,
      runSpacing: 8,
      children: [
        for (final group in groups.take(4))
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 7),
            decoration: BoxDecoration(
              color: MezaColors.surfaceVoid,
              borderRadius: BorderRadius.circular(999),
              border: Border.all(
                color: MezaColors.inkSubtle.withValues(alpha: 0.16),
              ),
            ),
            child: Text(
              _groupLabel(group),
              style: MezaTypography.labelSmall.copyWith(
                color: MezaColors.inkMuted,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
      ],
    );
  }

  String _groupLabel(GroupedAtom group) {
    final names = group.names;
    if (names != null && names.isNotEmpty) {
      final preview = names.take(3).join(', ');
      return '${group.label} (${group.count}): $preview';
    }
    return '${group.label} (${group.count})';
  }
}

// ignore: unused_element
class _CitedEmailList extends ConsumerWidget {
  const _CitedEmailList({required this.envelopes, required this.card});
  final List<MessageEnvelope> envelopes;
  final BriefingCard card;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    return SafeArea(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(20, 14, 20, 20),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              'Cited emails',
              style: MezaTypography.labelSmall.copyWith(
                color: MezaColors.accentEmber,
                letterSpacing: 2,
                fontWeight: FontWeight.w600,
              ),
            ),
            const SizedBox(height: 10),
            Flexible(
              child: ListView.separated(
                shrinkWrap: true,
                itemCount: envelopes.length,
                separatorBuilder: (_, __) => Divider(
                  height: 1,
                  thickness: 0.5,
                  color: MezaColors.inkSubtle.withValues(alpha: 0.12),
                ),
                itemBuilder: (_, i) {
                  final e = envelopes[i];
                  return _SwipeableEmailItem(
                    envelope: e,
                    card: card,
                    onTap: () {
                      Navigator.of(context).pop();
                      Navigator.of(context).push(MaterialPageRoute<void>(
                        builder: (_) => EmailDetailView(
                          envelope: e,
                          card: card,
                        ),
                      ));
                    },
                  );
                },
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _SwipeableEmailItem extends ConsumerWidget {
  const _SwipeableEmailItem({
    required this.envelope,
    required this.card,
    required this.onTap,
  });

  final MessageEnvelope envelope;
  final BriefingCard card;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    return Dismissible(
      key: ValueKey('swipe_${envelope.id}'),
      direction: DismissDirection.horizontal,
      background: Container(
        color: MezaColors.accentEmber.withValues(alpha: 0.15),
        alignment: Alignment.centerLeft,
        padding: const EdgeInsets.only(left: 20),
        child: Row(
          children: [
            Icon(
              envelope.unread ? Icons.mark_email_read : Icons.mark_email_unread,
              color: MezaColors.accentEmber,
            ),
            const SizedBox(width: 8),
            Text(
              envelope.unread ? 'Mark read' : 'Mark unread',
              style: MezaTypography.labelMedium.copyWith(
                color: MezaColors.accentEmber,
                fontWeight: FontWeight.w600,
              ),
            ),
          ],
        ),
      ),
      secondaryBackground: Container(
        color: MezaColors.accentEmber.withValues(alpha: 0.15),
        alignment: Alignment.centerRight,
        padding: const EdgeInsets.only(right: 20),
        child: Row(
          mainAxisAlignment: MainAxisAlignment.end,
          children: [
            Text(
              'Archive',
              style: MezaTypography.labelMedium.copyWith(
                color: MezaColors.accentEmber,
                fontWeight: FontWeight.w600,
              ),
            ),
            const SizedBox(width: 8),
            const Icon(Icons.archive_outlined, color: MezaColors.accentEmber),
          ],
        ),
      ),
      confirmDismiss: (direction) async {
        final storeAsync = ref.read(mailStoreProvider);
        final store = storeAsync.asData?.value;
        if (store == null) return false;

        final nowMs = DateTime.now().millisecondsSinceEpoch;
        final messenger = ScaffoldMessenger.of(context);

        try {
          if (direction == DismissDirection.startToEnd) {
            // Mark read/unread
            await store.markRead(
              messageId: envelope.id,
              read: envelope.unread,
              nowMs: nowMs,
            );
            if (envelope.unread) {
              await _ackActed(ref);
            }
            messenger.showSnackBar(
              SnackBar(
                content: Text(envelope.unread
                    ? 'Mark read queued'
                    : 'Mark unread queued'),
                duration: const Duration(seconds: 2),
              ),
            );
          } else {
            // Archive
            await store.archive(
              messageId: envelope.id,
              nowMs: nowMs,
            );
            await _ackActed(ref);
            messenger.showSnackBar(
              SnackBar(
                content: const Text('Archive queued'),
                duration: const Duration(seconds: 2),
                action: SnackBarAction(
                  label: 'Undo',
                  onPressed: () async {
                    await store.undoArchive(messageId: envelope.id);
                  },
                ),
              ),
            );
          }
          return true;
        } catch (e) {
          messenger.showSnackBar(
            SnackBar(
              content: Text('Failed: $e'),
              duration: const Duration(seconds: 2),
            ),
          );
          return false;
        }
      },
      child: ListTile(
        contentPadding: EdgeInsets.zero,
        title: Text(
          envelope.subject.isEmpty ? '(no subject)' : envelope.subject,
          style: MezaTypography.bodyLarge.copyWith(
            color: MezaColors.inkPrimary,
          ),
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
        subtitle: Text(
          envelope.fromAddress,
          style: MezaTypography.labelSmall.copyWith(
            color: MezaColors.inkMuted,
          ),
        ),
        onTap: onTap,
      ),
    );
  }

  Future<void> _ackActed(WidgetRef ref) async {
    try {
      final client = ref.read(gatewayClientProvider);
      final userId = ref.read(currentUserIdProvider);
      await client.ackBriefedItems(
        userId: userId,
        emailIds: [envelope.id],
      );
    } catch (_) {
      // The local optimistic action is still valid if the ack call fails.
    }
  }
}

class _CategoryTag extends StatelessWidget {
  const _CategoryTag({required this.category, required this.palette});
  final BriefingCategory category;
  final VoicePalette palette;

  @override
  Widget build(BuildContext context) {
    return Container(
      alignment: Alignment.centerLeft,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
        decoration: BoxDecoration(
          color: palette.primary.withValues(alpha: 0.16),
          borderRadius: BorderRadius.circular(999),
        ),
        child: Text(
          category.label.toUpperCase(),
          style: MezaTypography.labelMedium.copyWith(
            color: palette.primary,
            letterSpacing: 0.8,
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
    );
  }
}

class _PromptChip extends StatelessWidget {
  const _PromptChip({required this.label, required this.onTap});
  final String label;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(18),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
        decoration: BoxDecoration(
          color: MezaColors.surfaceOverlay,
          border: Border.all(
            color: MezaColors.inkSubtle.withValues(alpha: 0.3),
          ),
          borderRadius: BorderRadius.circular(18),
        ),
        child: Text(
          label,
          style: MezaTypography.labelMedium.copyWith(
            color: MezaColors.inkMuted,
          ),
        ),
      ),
    );
  }
}

// ── Deck header ────────────────────────────────────────────────────

class _DeckHeader extends StatelessWidget {
  const _DeckHeader({
    required this.index,
    required this.total,
    required this.category,
  });
  final int index;
  final int total;
  final BriefingCategory category;

  @override
  Widget build(BuildContext context) {
    return Row(
      children: [
        Text(
          '${index + 1} of $total',
          style: MezaTypography.labelMedium.copyWith(
            color: MezaColors.inkSubtle,
            letterSpacing: 0.4,
          ),
        ),
        const SizedBox(width: 12),
        Expanded(
          child: Row(
            children: List.generate(total, (i) {
              final active = i == index;
              return Expanded(
                child: Padding(
                  padding: EdgeInsets.only(right: i == total - 1 ? 0 : 4),
                  child: AnimatedContainer(
                    duration: const Duration(milliseconds: 220),
                    height: 3,
                    decoration: BoxDecoration(
                      color: active
                          ? MezaColors.accentEmerald
                          : MezaColors.inkSubtle.withValues(alpha: 0.25),
                      borderRadius: BorderRadius.circular(2),
                    ),
                  ),
                ),
              );
            }),
          ),
        ),
      ],
    );
  }
}

// ── Ask bar (hold-to-speak + prev/next) ────────────────────────────

class _AskBar extends StatelessWidget {
  const _AskBar({
    required this.isAsking,
    required this.isTranscribing,
    required this.isSpeaking,
    required this.palette,
    required this.onStart,
    required this.onStop,
    required this.onCancel,
    required this.onPrev,
    required this.onNext,
  });

  final bool isAsking;
  final bool isTranscribing;
  final bool isSpeaking;
  final VoicePalette palette;
  final VoidCallback onStart;
  final VoidCallback onStop;
  final VoidCallback onCancel;
  final VoidCallback? onPrev;
  final VoidCallback? onNext;

  @override
  Widget build(BuildContext context) {
    final busy = isTranscribing || isSpeaking;
    final Color fill;
    final Color fg;
    final IconData icon;
    final String label;
    if (isAsking) {
      fill = MezaColors.accentEmber;
      fg = MezaColors.surfaceVoid;
      icon = Icons.mic;
      label = 'listening…';
    } else if (isTranscribing) {
      fill = MezaColors.surfaceOverlay;
      fg = MezaColors.inkMuted;
      icon = Icons.hourglass_top_rounded;
      label = 'transcribing…';
    } else if (isSpeaking) {
      fill = MezaColors.surfaceOverlay;
      fg = MezaColors.inkMuted;
      icon = Icons.volume_up_rounded;
      label = 'answering…';
    } else {
      fill = MezaColors.accentEmerald;
      fg = MezaColors.surfaceVoid;
      icon = Icons.mic_none;
      label = 'hold to ask';
    }

    return Row(
      children: [
        _NavButton(icon: Icons.arrow_back_ios_new, onTap: onPrev),
        const SizedBox(width: 12),
        Expanded(
          child: Listener(
            onPointerDown: busy ? null : (_) => onStart(),
            onPointerUp: busy ? null : (_) => onStop(),
            onPointerCancel: busy ? null : (_) => onCancel(),
            child: AnimatedContainer(
              duration: const Duration(milliseconds: 200),
              height: 52,
              decoration: BoxDecoration(
                color: fill,
                borderRadius: BorderRadius.circular(26),
                boxShadow: isAsking
                    ? [
                        BoxShadow(
                          color: MezaColors.accentEmber.withValues(alpha: 0.35),
                          blurRadius: 16,
                          spreadRadius: 2,
                        ),
                      ]
                    : null,
              ),
              child: Center(
                child: Row(
                  mainAxisAlignment: MainAxisAlignment.center,
                  children: [
                    Icon(icon, color: fg, size: 20),
                    const SizedBox(width: 8),
                    Text(
                      label,
                      style: MezaTypography.labelLarge.copyWith(
                        color: fg,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
        const SizedBox(width: 12),
        _NavButton(icon: Icons.arrow_forward_ios, onTap: onNext),
      ],
    );
  }
}

class _NavButton extends StatelessWidget {
  const _NavButton({required this.icon, required this.onTap});
  final IconData icon;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final enabled = onTap != null;
    return Material(
      color: MezaColors.surfaceRaised,
      shape: const CircleBorder(),
      child: InkWell(
        customBorder: const CircleBorder(),
        onTap: onTap,
        child: SizedBox(
          width: 44,
          height: 44,
          child: Icon(
            icon,
            size: 16,
            color: enabled
                ? MezaColors.inkPrimary
                : MezaColors.inkSubtle.withValues(alpha: 0.4),
          ),
        ),
      ),
    );
  }
}

// ── Answer bubble ──────────────────────────────────────────────────

class _AnswerBubble extends StatelessWidget {
  const _AnswerBubble({required this.answer, required this.error});
  final String? answer;
  final String? error;

  @override
  Widget build(BuildContext context) {
    if (answer == null && error == null) {
      return const SizedBox(height: 4);
    }
    final text = error ?? answer!;
    final isError = error != null;
    return Container(
      width: double.infinity,
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
      decoration: BoxDecoration(
        color: isError
            ? MezaColors.accentEmber.withValues(alpha: 0.12)
            : MezaColors.surfaceOverlay,
        borderRadius: BorderRadius.circular(14),
        border: Border.all(
          color: isError
              ? MezaColors.accentEmber.withValues(alpha: 0.35)
              : MezaColors.inkSubtle.withValues(alpha: 0.18),
        ),
      ),
      child: Text(
        text,
        style: MezaTypography.bodyMedium.copyWith(
          color: isError ? MezaColors.accentEmber : MezaColors.inkPrimary,
          height: 1.4,
        ),
      ),
    );
  }
}

// ── Recommended action widget ───────────────────────────────────────

class _RecommendedActionWidget extends ConsumerWidget {
  const _RecommendedActionWidget({
    required this.card,
    required this.action,
    required this.palette,
  });

  final BriefingCard card;
  final RecommendedAction action;
  final VoicePalette palette;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    return Container(
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: MezaColors.accentEmerald.withValues(alpha: 0.12),
        borderRadius: BorderRadius.circular(14),
        border: Border.all(
          color: MezaColors.accentEmerald.withValues(alpha: 0.35),
          width: 0.5,
        ),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(
                _iconForAction(action.kind),
                size: 18,
                color: MezaColors.accentEmerald,
              ),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  action.verbLabel,
                  style: MezaTypography.labelLarge.copyWith(
                    color: MezaColors.accentEmerald,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ),
              _ConfidenceChip(confidence: action.confidence),
            ],
          ),
          if (action.hasBodyDraft) ...[
            const SizedBox(height: 10),
            Container(
              padding: const EdgeInsets.all(12),
              decoration: BoxDecoration(
                color: MezaColors.surfaceRaised,
                borderRadius: BorderRadius.circular(10),
              ),
              child: Text(
                action.bodyDraft!,
                style: MezaTypography.bodyMedium.copyWith(
                  color: MezaColors.inkPrimary,
                  height: 1.4,
                ),
              ),
            ),
          ],
          const SizedBox(height: 10),
          Row(
            children: [
              _ActionButton(
                label: _primaryLabel(action.kind),
                onTap: () => _executeAction(context, ref),
              ),
              const SizedBox(width: 8),
              if (action.kind != RecommendedActionKind.archive)
                _ActionButton(
                  label: 'Skip',
                  isSecondary: true,
                  onTap: () {},
                ),
            ],
          ),
        ],
      ),
    );
  }

  IconData _iconForAction(RecommendedActionKind kind) {
    return switch (kind) {
      RecommendedActionKind.reply => Icons.reply,
      RecommendedActionKind.replyAll => Icons.reply_all,
      RecommendedActionKind.decline => Icons.block,
      RecommendedActionKind.acceptMeeting => Icons.event_available,
      RecommendedActionKind.proposeTime => Icons.schedule,
      RecommendedActionKind.archive => Icons.archive,
      RecommendedActionKind.snooze => Icons.snooze,
      RecommendedActionKind.unsubscribe => Icons.unsubscribe,
      RecommendedActionKind.forwardTo => Icons.forward,
      RecommendedActionKind.markDone => Icons.check_circle,
    };
  }

  String _primaryLabel(RecommendedActionKind kind) {
    return switch (kind) {
      RecommendedActionKind.reply => 'Reply',
      RecommendedActionKind.replyAll => 'Reply all',
      RecommendedActionKind.decline => 'Decline',
      RecommendedActionKind.acceptMeeting => 'Accept',
      RecommendedActionKind.proposeTime => 'Propose',
      RecommendedActionKind.archive => 'Archive',
      RecommendedActionKind.snooze => 'Snooze',
      RecommendedActionKind.unsubscribe => 'Unsubscribe',
      RecommendedActionKind.forwardTo => 'Forward',
      RecommendedActionKind.markDone => 'Mark done',
    };
  }

  Future<void> _executeAction(BuildContext context, WidgetRef ref) async {
    HapticFeedback.mediumImpact();
    final store = ref.read(mailStoreProvider).asData?.value;
    if (store == null) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Mail cache is still loading')),
      );
      return;
    }
    final envelopes = await store.findByIds(card.evidenceEmailIds);
    if (!context.mounted) return;
    if (envelopes.isEmpty) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Cited mail is not on this device yet')),
      );
      return;
    }
    Navigator.of(context).push(MaterialPageRoute<void>(
      builder: (_) => EmailExplorationView(card: card, envelopes: envelopes),
    ));
  }
}

class _ConfidenceChip extends StatelessWidget {
  const _ConfidenceChip({required this.confidence});
  final RecommendedConfidence confidence;

  @override
  Widget build(BuildContext context) {
    final (label, color) = switch (confidence) {
      RecommendedConfidence.high => ('High', MezaColors.accentEmerald),
      RecommendedConfidence.medium => ('Medium', MezaColors.accentEmber),
      RecommendedConfidence.low => ('Low', MezaColors.inkMuted),
    };
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
      decoration: BoxDecoration(
        color: color.withValues(alpha: 0.15),
        borderRadius: BorderRadius.circular(8),
      ),
      child: Text(
        label,
        style: MezaTypography.labelSmall.copyWith(
          color: color,
          fontWeight: FontWeight.w600,
        ),
      ),
    );
  }
}

class _ActionButton extends StatelessWidget {
  const _ActionButton({
    required this.label,
    required this.onTap,
    this.isSecondary = false,
  });

  final String label;
  final VoidCallback onTap;
  final bool isSecondary;

  @override
  Widget build(BuildContext context) {
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(10),
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
        decoration: BoxDecoration(
          color: isSecondary
              ? MezaColors.surfaceOverlay
              : MezaColors.accentEmerald,
          borderRadius: BorderRadius.circular(10),
        ),
        child: Text(
          label,
          style: MezaTypography.labelMedium.copyWith(
            color: isSecondary ? MezaColors.inkPrimary : MezaColors.surfaceVoid,
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
    );
  }
}
