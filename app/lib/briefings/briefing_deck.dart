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

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../companion/meza_character.dart';
import '../design/tokens.dart';
import '../stt/groq_stt.dart';
import '../stt/web_stt_stub.dart'
    if (dart.library.html) '../stt/web_stt.dart';
import '../tts/meza_tts.dart';
import '../tts/web_tts_stub.dart'
    if (dart.library.html) '../tts/web_tts.dart';
import 'briefing_model.dart';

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

  // Voice dive-in plumbing. We manage a one-shot recording per question
  // so the deck doesn't depend on the full SttPipeline (which emits
  // intents, not raw transcripts).
  GroqStt? _stt;
  WebSttSession? _webStt;
  final WebTtsService _webTts = WebTtsService();

  // Monotonic session id — incremented on every start/cancel so late
  // callbacks (web onend, native post-stop transcribe) can be ignored
  // if the user has moved on.
  int _askSession = 0;
  // Session id the web STT callback should match before committing a
  // transcript. Null means "no active web recording" — any in-flight
  // callback is ignored. Snapshotted at start (not read from
  // _askSession at callback time — that field is mutable and can be
  // bumped by a subsequent start/cancel before onend fires).
  int? _webActiveSession;
  // Token for pending delayed TTS on card advance. Incremented whenever
  // we advance or the user starts speaking, so the previous delayed
  // speak becomes a no-op.
  int _speakToken = 0;

  @override
  void initState() {
    super.initState();
    if (kIsWeb && isSpeechRecognitionSupported) {
      _webStt = WebSttSession(
        onInterimResult: (_) {},
        onFinalResult: (t) {
          final s = _webActiveSession;
          if (s == null) return; // cancelled / disposed
          _webActiveSession = null;
          _onVoiceQuestion(t, s);
        },
      );
    } else {
      _stt = GroqStt();
    }

    if (widget.autoSpeakIntro && widget.briefing.spokenIntro.isNotEmpty) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        _speak(widget.briefing.spokenIntro);
      });
    }
  }

  @override
  void dispose() {
    // Stop any in-flight speech so it doesn't bleed into the next screen.
    _webActiveSession = null;
    _webTts.stop();
    final tts = ref.read(mezaTtsProvider).valueOrNull;
    tts?.stop();
    _stt?.dispose();
    _webStt?.dispose();
    super.dispose();
  }

  // ── Voice dive-in ────────────────────────────────────────────────

  Future<void> _startListening() async {
    if (_isAsking || _isTranscribing) return;
    // Invalidate any pending delayed speak (e.g. card-advance intro).
    _speakToken++;
    // New session — any late callback from a prior session is discarded.
    final session = ++_askSession;

    // Silence any active TTS before opening the mic so Meza's own voice
    // doesn't bleed into the recording.
    if (_isSpeaking) {
      if (kIsWeb) {
        _webTts.stop();
      } else {
        final tts = ref.read(mezaTtsProvider).valueOrNull;
        await tts?.stop();
      }
    }

    if (!mounted || session != _askSession) return;
    setState(() {
      _isAsking = true;
      _isSpeaking = false;
      _lastError = null;
    });
    HapticFeedback.selectionClick();

    if (kIsWeb) {
      _webActiveSession = session;
      _webStt?.start();
    } else {
      await _stt?.start();
      if (!mounted) return;
      // Session may have advanced while start() was pending.
      if (session != _askSession) {
        // User already released / cancelled — tear the mic back down.
        await _stt?.cancel();
        return;
      }
      if (_stt?.isRecording != true) {
        setState(() {
          _isAsking = false;
          _lastError =
              "I couldn't open the mic. Check permissions and try again.";
        });
      }
    }
  }

  Future<void> _stopListening() async {
    if (!_isAsking) return;
    final session = _askSession;
    if (kIsWeb) {
      _webStt?.stop();
      // Web path: onFinalResult fires asynchronously via onend. Safety
      // fallback resets state if no result arrives in 4s.
      Timer(const Duration(seconds: 4), () {
        if (!mounted) return;
        if (session == _askSession && _isAsking) {
          setState(() => _isAsking = false);
        }
      });
    } else {
      // Native: flip to "transcribing…" so the UI is honest about the
      // Groq upload latency.
      setState(() {
        _isAsking = false;
        _isTranscribing = true;
      });
      final transcript = await _stt?.stopAndTranscribe();
      if (!mounted) return;
      if (session != _askSession) {
        // Cancelled / restarted mid-upload — discard.
        setState(() => _isTranscribing = false);
        return;
      }
      setState(() => _isTranscribing = false);
      if (transcript == null || transcript.trim().isEmpty) {
        setState(() {
          _lastError =
              "I didn't quite catch that. Try holding the button a touch longer.";
        });
        return;
      }
      await _onVoiceQuestion(transcript, session);
    }
  }

  Future<void> _cancelListening() async {
    if (!_isAsking && !_isTranscribing) return;
    // Invalidate the session so any late web/native callback is ignored.
    _askSession++;
    if (kIsWeb) {
      _webActiveSession = null;
      _webStt?.stop();
    } else {
      await _stt?.cancel();
    }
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
      if (kIsWeb) {
        _webTts.stop();
      } else {
        final tts = ref.read(mezaTtsProvider).valueOrNull;
        await tts?.stop();
      }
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
    if (kIsWeb) {
      await _webTts.speak(text);
      return;
    }
    final tts = ref.read(mezaTtsProvider).valueOrNull;
    if (tts == null) return;
    await tts.speak(text);
    // If a newer speak started, the newer call owns the state.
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
            style: MezaTypography.bodyLarge
                .copyWith(color: MezaColors.inkMuted),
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
      if (kIsWeb) {
        _webTts.stop();
      } else {
        final tts = ref.read(mezaTtsProvider).valueOrNull;
        tts?.stop();
      }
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
    return Container(
      decoration: BoxDecoration(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.circular(24),
        border: Border.all(
          color: palette.primary.withValues(alpha: 0.22),
        ),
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
                child: _CategoryTag(
                    category: card.category, palette: palette),
              ),
            ],
          ),
          const SizedBox(height: 16),
          Text(
            card.headline,
            style: MezaTypography.titleLarge.copyWith(
              color: MezaColors.inkPrimary,
              height: 1.2,
              fontWeight: FontWeight.w600,
            ),
          ),
          const SizedBox(height: 10),
          Expanded(
            child: SingleChildScrollView(
              child: Text(
                card.body,
                style: MezaTypography.bodyLarge.copyWith(
                  color: MezaColors.inkPrimary.withValues(alpha: 0.86),
                  height: 1.45,
                ),
              ),
            ),
          ),
          const SizedBox(height: 12),
          if (card.diveInPrompts.isNotEmpty)
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: card.diveInPrompts
                  .map((p) => _PromptChip(label: p, onTap: () => onPromptTap(p)))
                  .toList(),
            ),
        ],
      ),
    );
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
                  padding:
                      EdgeInsets.only(right: i == total - 1 ? 0 : 4),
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
                          color: MezaColors.accentEmber
                              .withValues(alpha: 0.35),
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
