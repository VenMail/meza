// Briefing intro — the "wow" moment after Gmail is connected.
//
// Replaces the old FirstMoment "tell me about someone important" flow.
// Instead of asking the user a hard question on day one, we immediately
// show value: Meza fetches their inbox briefing and reads it to them
// as swipeable flash cards.
//
// Flow:
//   1. Entry: Meza greets the user by name, says she's pulling their briefing.
//   2. Loading: brief spinner while cards are fetched.
//   3. Cards: horizontal PageView, each card auto-read on appearance.
//      User can swipe to advance or wait for auto-advance after audio ends.
//   4. Done: "You're all caught up." → onComplete.
//
// TTS:
//   • Web  → WebTtsService (Kokoro via HTTP, dart:html AudioElement).
//   • Native → MezaTts (flutter_tts + KokoroTts fallback via Riverpod).

import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../companion/meza_character.dart';
import '../companion/meza_speech.dart';
import '../design/tokens.dart';
import '../digest/digest_model.dart';
import '../tts/meza_tts.dart';
import '../tts/web_tts_stub.dart'
    if (dart.library.html) '../tts/web_tts.dart';

class BriefingIntro extends ConsumerStatefulWidget {
  const BriefingIntro({
    super.key,
    required this.voicePalette,
    required this.userName,
    required this.fetchCards,
    required this.onComplete,
  });

  final VoicePalette voicePalette;
  final String userName;
  final Future<List<DigestCard>> Function() fetchCards;
  final VoidCallback onComplete;

  @override
  ConsumerState<BriefingIntro> createState() => _BriefingIntroState();
}

enum _Phase { greeting, loading, cards, done }

class _BriefingIntroState extends ConsumerState<BriefingIntro> {
  _Phase _phase = _Phase.greeting;
  List<DigestCard> _cards = const [];
  int _cardIndex = 0;
  MezaMood _mood = MezaMood.curious;
  String _subtitle = '';

  final _meza = MezaCharacterController();
  late final SpeechDriver _driver;
  final _webTts = WebTtsService();
  final _pageCtrl = PageController();

  bool _autoAdvancing = false;

  // Web-only gate: browsers reset the audio context on every page load /
  // OAuth redirect. We can't call audio.play() without a prior user gesture
  // or it rejects immediately (autoplay policy). Show a "tap to begin"
  // screen on web so the user's tap both establishes sticky user activation
  // (unlocking audio for the whole session) AND starts the briefing flow.
  // On native, there is no autoplay restriction — we start immediately.
  bool _webStarted = !kIsWeb;

  @override
  void initState() {
    super.initState();
    _driver = SpeechDriver(_meza);
    if (!kIsWeb) {
      // Native: start immediately — no autoplay restriction.
      WidgetsBinding.instance.addPostFrameCallback((_) => _start());
    }
    // Web: wait for the user to tap the "start" prompt.
  }

  @override
  void dispose() {
    _driver.cancel();
    _pageCtrl.dispose();
    _meza.dispose();
    super.dispose();
  }

  // ── Web start gate ────────────────────────────────────────────────────────

  // Called when the user taps the "tap to hear" prompt on web.
  // The tap itself establishes sticky user activation in the browser,
  // unlocking audio.play() for the rest of the session.
  void _handleWebStart() {
    setState(() => _webStarted = true);
    _start();
  }

  // ── TTS ──────────────────────────────────────────────────────────────────

  Future<void> _speak(String text) async {
    _driver.cancel();
    final t0 = DateTime.now();
    if (kIsWeb) {
      await _webTts.speak(text);
    } else {
      final ttsAsync = ref.read(mezaTtsProvider);
      final completer = Completer<void>();
      ttsAsync.whenData((tts) async {
        await tts.speak(text, driver: _driver);
        if (!completer.isCompleted) completer.complete();
      });
      // If TTS provider not ready yet, fire-and-forget.
      if (ttsAsync.hasValue) {
        await completer.future.timeout(
          const Duration(seconds: 60),
          onTimeout: () {},
        );
      }
    }
    // Safety floor: ensure text is visible for a minimum reading time even
    // when TTS is silent (API down, first load before audio unlocked).
    // Estimate ~320 ms/word (comfortable read pace) floored at 1.5s.
    final words = text.split(' ').length;
    final floor = Duration(milliseconds: (words * 320).clamp(1500, 18000));
    final elapsed = DateTime.now().difference(t0);
    if (elapsed < floor) {
      await Future<void>.delayed(floor - elapsed);
    }
  }

  // ── Phases ───────────────────────────────────────────────────────────────

  Future<void> _start() async {
    final name = widget.userName.trim();
    final greeting = name.isEmpty
        ? 'Hey! I just got access to your inbox. Give me a moment…'
        : 'Hey $name! I just got access to your inbox. Give me a moment…';

    setState(() {
      _phase = _Phase.greeting;
      _mood = MezaMood.delighted;
      _subtitle = greeting;
    });
    _meza.react(MezaReaction.giggle);

    await _speak(greeting);
    if (!mounted) return;

    setState(() {
      _phase = _Phase.loading;
      _mood = MezaMood.thinking;
      _subtitle = 'Reading your inbox…';
    });

    final cards = await widget.fetchCards();
    if (!mounted) return;

    if (cards.isEmpty) {
      setState(() {
        _phase = _Phase.done;
        _mood = MezaMood.warm;
        _subtitle = "Your inbox is quiet. I'll check back when something lands.";
      });
      await _speak(_subtitle);
      if (!mounted) return;
      await Future<void>.delayed(const Duration(seconds: 2));
      if (mounted) widget.onComplete();
      return;
    }

    setState(() {
      _cards = cards;
      _phase = _Phase.cards;
      _cardIndex = 0;
      _mood = cards[0].mood;
      _subtitle = '';
    });

    await _readCard(0);
  }

  Future<void> _readCard(int index) async {
    if (!mounted || index >= _cards.length) return;
    final card = _cards[index];
    setState(() {
      _mood = card.mood;
      _cardIndex = index;
    });
    _meza.react(MezaReaction.acknowledge);
    await _speak(card.spokenLine);
    if (!mounted) return;

    // Auto-advance to next card after a short breath pause.
    if (index + 1 < _cards.length) {
      setState(() => _autoAdvancing = true);
      await Future<void>.delayed(const Duration(milliseconds: 700));
      if (!mounted) return;
      setState(() => _autoAdvancing = false);
      _pageCtrl.animateToPage(
        index + 1,
        duration: const Duration(milliseconds: 420),
        curve: Curves.easeOutCubic,
      );
      await _readCard(index + 1);
    } else {
      // All cards done.
      const outro = "That's your morning brief. You're all caught up!";
      setState(() {
        _phase = _Phase.done;
        _mood = MezaMood.delighted;
        _subtitle = outro;
      });
      _meza.react(MezaReaction.giggle);
      await _speak(outro);
      if (!mounted) return;
      await Future<void>.delayed(const Duration(seconds: 1));
      if (mounted) widget.onComplete();
    }
  }

  void _onPageChanged(int index) {
    if (_autoAdvancing) return; // driven programmatically, don't re-read
    // User swiped manually — cancel current audio and read the new card.
    _driver.cancel();
    _webTts.stop();
    _readCard(index);
  }

  // ── Build ─────────────────────────────────────────────────────────────────

  @override
  Widget build(BuildContext context) {
    // Web: gate behind a user tap so audio.play() is always within
    // sticky user activation context (required by browser autoplay policy).
    if (!_webStarted) {
      return _buildWebStartPrompt();
    }
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      body: Stack(
        children: [
          // Ambient gradient matching voice palette.
          AnimatedContainer(
            duration: const Duration(milliseconds: 600),
            curve: Curves.easeOutCubic,
            decoration: BoxDecoration(
              gradient: RadialGradient(
                center: const Alignment(0.0, -0.55),
                radius: 1.3,
                colors: [
                  widget.voicePalette.primary.withValues(alpha: 0.18),
                  MezaColors.surfaceVoid,
                ],
                stops: const [0, 0.75],
              ),
            ),
          ),

          SafeArea(
            child: Column(
              children: [
                const SizedBox(height: 28),

                // Meza character.
                MezaCharacter(
                  palette: widget.voicePalette,
                  mood: _mood,
                  size: 140,
                  controller: _meza,
                ),

                const SizedBox(height: 20),

                // Content area: loading / subtitle / cards.
                Expanded(
                  child: AnimatedSwitcher(
                    duration: const Duration(milliseconds: 380),
                    switchInCurve: Curves.easeOutCubic,
                    child: _buildPhaseContent(),
                  ),
                ),

                // Progress dots (cards phase only).
                if (_phase == _Phase.cards && _cards.length > 1)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 12),
                    child: _ProgressDots(
                      count: _cards.length,
                      current: _cardIndex,
                      palette: widget.voicePalette,
                    ),
                  ),

                const SizedBox(height: 20),
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildWebStartPrompt() {
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      body: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTap: _handleWebStart,
        child: SizedBox.expand(
          child: Column(
            mainAxisAlignment: MainAxisAlignment.center,
            children: [
              MezaCharacter(
                palette: widget.voicePalette,
                mood: MezaMood.curious,
                size: 140,
                controller: _meza,
              ),
              const SizedBox(height: 32),
              Text(
                widget.userName.isEmpty
                    ? 'Tap to hear your briefing'
                    : 'Tap to hear your briefing, ${widget.userName.split(' ').first}',
                textAlign: TextAlign.center,
                style: MezaTypography.displaySmall.copyWith(
                  color: MezaColors.inkPrimary,
                  fontSize: 22,
                  height: 1.4,
                ),
              ),
              const SizedBox(height: 20),
              Container(
                padding: const EdgeInsets.symmetric(
                  horizontal: 28,
                  vertical: 14,
                ),
                decoration: BoxDecoration(
                  color: MezaColors.accentEmerald,
                  borderRadius: BorderRadius.circular(32),
                ),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    const Icon(
                      Icons.play_arrow_rounded,
                      color: MezaColors.surfaceVoid,
                      size: 22,
                    ),
                    const SizedBox(width: 8),
                    Text(
                      'Start',
                      style: MezaTypography.labelLarge.copyWith(
                        color: MezaColors.surfaceVoid,
                        fontWeight: FontWeight.w700,
                        fontSize: 16,
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildPhaseContent() {
    switch (_phase) {
      case _Phase.greeting:
        return Padding(
          key: const ValueKey('greeting'),
          padding: const EdgeInsets.symmetric(horizontal: 32),
          child: Center(
            child: Text(
              _subtitle,
              textAlign: TextAlign.center,
              style: MezaTypography.displaySmall.copyWith(
                color: MezaColors.inkPrimary,
                fontSize: 22,
                height: 1.4,
              ),
            ),
          ),
        );

      case _Phase.loading:
        return Column(
          key: const ValueKey('loading'),
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            CircularProgressIndicator(
              color: widget.voicePalette.primary,
              strokeWidth: 2,
            ),
            const SizedBox(height: 20),
            Text(
              _subtitle,
              style: MezaTypography.bodyLarge.copyWith(
                color: MezaColors.inkMuted,
              ),
            ),
          ],
        );

      case _Phase.cards:
        return PageView.builder(
          key: const ValueKey('cards'),
          controller: _pageCtrl,
          onPageChanged: _onPageChanged,
          itemCount: _cards.length,
          itemBuilder: (_, i) => _BriefingCard(
            card: _cards[i],
            palette: widget.voicePalette,
            isActive: i == _cardIndex,
          ),
        );

      case _Phase.done:
        return Padding(
          key: const ValueKey('done'),
          padding: const EdgeInsets.symmetric(horizontal: 32),
          child: Center(
            child: Text(
              _subtitle,
              textAlign: TextAlign.center,
              style: MezaTypography.displaySmall.copyWith(
                color: MezaColors.inkPrimary,
                fontSize: 22,
                height: 1.4,
              ),
            ),
          ),
        );
    }
  }
}

// ── Flash card widget ──────────────────────────────────────────────────────

class _BriefingCard extends StatelessWidget {
  const _BriefingCard({
    required this.card,
    required this.palette,
    required this.isActive,
  });

  final DigestCard card;
  final VoicePalette palette;
  final bool isActive;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 20, vertical: 8),
      child: AnimatedScale(
        scale: isActive ? 1.0 : 0.95,
        duration: const Duration(milliseconds: 300),
        curve: Curves.easeOutCubic,
        child: Container(
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(24),
            color: MezaColors.surfaceRaised,
            border: Border.all(
              color: isActive
                  ? palette.primary.withValues(alpha: 0.35)
                  : Colors.transparent,
              width: 1.5,
            ),
            boxShadow: isActive
                ? [
                    BoxShadow(
                      color: palette.primary.withValues(alpha: 0.12),
                      blurRadius: 32,
                      spreadRadius: 4,
                    ),
                  ]
                : null,
          ),
          padding: const EdgeInsets.all(28),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              // Kind badge.
              _KindBadge(kind: card.kind, palette: palette),
              const SizedBox(height: 20),

              // Headline.
              Text(
                card.headline,
                style: MezaTypography.displaySmall.copyWith(
                  color: MezaColors.inkPrimary,
                  fontSize: 24,
                  fontWeight: FontWeight.w600,
                  height: 1.3,
                ),
              ),
              const SizedBox(height: 14),

              // Body.
              Expanded(
                child: Text(
                  card.body,
                  style: MezaTypography.bodyLarge.copyWith(
                    color: MezaColors.inkMuted,
                    height: 1.55,
                  ),
                  overflow: TextOverflow.fade,
                ),
              ),

              // Swipe hint.
              const SizedBox(height: 12),
              Row(
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
                  const Icon(
                    Icons.swipe_left_rounded,
                    color: MezaColors.inkSubtle,
                    size: 18,
                  ),
                  const SizedBox(width: 6),
                  Text(
                    'swipe for next',
                    style: MezaTypography.bodyLarge.copyWith(
                      color: MezaColors.inkSubtle,
                      fontSize: 12,
                    ),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}

// ── Kind badge ─────────────────────────────────────────────────────────────

class _KindBadge extends StatelessWidget {
  const _KindBadge({required this.kind, required this.palette});

  final CardKind kind;
  final VoicePalette palette;

  @override
  Widget build(BuildContext context) {
    final (label, icon) = switch (kind) {
      CardKind.lovedOnes    => ('People', Icons.favorite_border_rounded),
      CardKind.reply        => ('Reply needed', Icons.reply_rounded),
      CardKind.important    => ('Important', Icons.priority_high_rounded),
      CardKind.bill         => ('Bill', Icons.receipt_long_rounded),
      CardKind.newsletter   => ('Newsletter', Icons.article_outlined),
      CardKind.peopleGap    => ('Check in', Icons.person_outline_rounded),
      CardKind.growthNudge  => ('Opportunity', Icons.trending_up_rounded),
    };

    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Container(
          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(20),
            color: palette.primary.withValues(alpha: 0.14),
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(icon, color: palette.primary, size: 14),
              const SizedBox(width: 5),
              Text(
                label,
                style: MezaTypography.bodyLarge.copyWith(
                  color: palette.primary,
                  fontSize: 12,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ],
          ),
        ),
      ],
    );
  }
}

// ── Progress dots ─────────────────────────────────────────────────────────

class _ProgressDots extends StatelessWidget {
  const _ProgressDots({
    required this.count,
    required this.current,
    required this.palette,
  });

  final int count;
  final int current;
  final VoicePalette palette;

  @override
  Widget build(BuildContext context) {
    return Row(
      mainAxisAlignment: MainAxisAlignment.center,
      children: List.generate(count, (i) {
        final active = i == current;
        return AnimatedContainer(
          duration: const Duration(milliseconds: 250),
          margin: const EdgeInsets.symmetric(horizontal: 3),
          width: active ? 20 : 6,
          height: 6,
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(3),
            color: active
                ? palette.primary
                : palette.primary.withValues(alpha: 0.25),
          ),
        );
      }),
    );
  }
}
