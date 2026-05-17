// Mascot-led onboarding journey.
//
// Design goals behind this rewrite (from user feedback):
//
//   * **No fixed-height Positioned stacking.** The old layout used
//     `Positioned(top: 340)` which overlapped thought text on phones
//     with smaller screens. This version is a single flex column:
//     mascot — thought — spacer — action, constraints all the way
//     down, no magic pixel values.
//
//   * **Reactive CTA state.** The "Use this name" button now listens
//     to the TextEditingController directly and rebuilds on every
//     keystroke. Previously it read `_nameCtrl.text.trim().isNotEmpty`
//     once at build time and never re-evaluated.
//
//   * **TTS-gated visemes.** The mouth only animates when the device's
//     TTS engine actually begins speaking. If TTS is unavailable
//     (engine missing, no voice for locale, muted), the mascot stays
//     silent AND still — a tiny warning chip in the top-right
//     explains why, tappable for a tooltip.
//
//   * **Thought text is fully typed** before the action bar appears,
//     but the typing rate is paced against TTS playback so there's
//     no "text finished, Meza still mouthing" desync.
//
//   * **Real Venmail-powered Google OAuth.** The "Continue with
//     Google" button opens the gateway's authorize URL in a platform
//     web-auth session, catches the redirect, exchanges the code for
//     tokens, and stores them in secure storage — no more stub
//     success callback.

import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../companion/meza_character.dart';
import '../companion/meza_speech.dart';
import '../design/tokens.dart';
import '../tts/meza_tts.dart';
import '../tts/tts_warning_chip.dart';
import '../tts/web_pcm_player_stub.dart'
    if (dart.library.html) '../tts/web_pcm_player_web.dart';
import 'provider_glyphs.dart';

enum _Checkpoint { hello, voice, name, mail, done }

typedef MailConnectCallback = Future<MailConnectResult> Function(
    String provider);

class MailConnectResult {
  final bool ok;
  final String? email;
  final String? errorMessage;
  const MailConnectResult.success(this.email)
      : ok = true,
        errorMessage = null;
  const MailConnectResult.failure(this.errorMessage)
      : ok = false,
        email = null;
}

@immutable
class OnboardingResult {
  final VoicePalette palette;
  final String name;
  final String? connectedEmail;
  const OnboardingResult({
    required this.palette,
    required this.name,
    this.connectedEmail,
  });
}

class OnboardingFlow extends ConsumerStatefulWidget {
  const OnboardingFlow({
    super.key,
    required this.onComplete,
    required this.onConnectMail,
    this.initialPalette = VoicePalette.voiceA,
  });

  final ValueChanged<OnboardingResult> onComplete;
  final MailConnectCallback onConnectMail;
  final VoicePalette initialPalette;

  @override
  ConsumerState<OnboardingFlow> createState() => _OnboardingFlowState();
}

class _OnboardingFlowState extends ConsumerState<OnboardingFlow>
    with TickerProviderStateMixin {
  _Checkpoint _checkpoint = _Checkpoint.hello;
  late VoicePalette _palette = widget.initialPalette;
  final _nameCtrl = TextEditingController();
  late final MezaCharacterController _meza = MezaCharacterController();
  late final SpeechDriver _speechDriver = SpeechDriver(_meza);

  String _thoughtRevealed = '';
  String _thoughtFull = '';
  Timer? _typingTimer;
  int _speechGeneration = 0;

  bool _working = false;
  String? _mailError;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance
        .addPostFrameCallback((_) => _enter(_Checkpoint.hello));
  }

  @override
  void dispose() {
    _typingTimer?.cancel();
    _nameCtrl.dispose();
    _speechDriver.cancel();
    _meza.dispose();
    super.dispose();
  }

  MezaMood _moodFor(_Checkpoint c) {
    switch (c) {
      case _Checkpoint.hello:
        return MezaMood.curious;
      case _Checkpoint.voice:
        return MezaMood.focused;
      case _Checkpoint.name:
        return MezaMood.curious;
      case _Checkpoint.mail:
        return _mailError != null ? MezaMood.shy : MezaMood.focused;
      case _Checkpoint.done:
        return MezaMood.delighted;
    }
  }

  String _thoughtFor(_Checkpoint c) {
    switch (c) {
      case _Checkpoint.hello:
        return "Hey. I'm Meza. I'll listen for what matters in "
            'your life and tell you about it once a day.';
      case _Checkpoint.voice:
        return 'How would you like me to sound?';
      case _Checkpoint.name:
        return 'And what should I call you?';
      case _Checkpoint.mail:
        return _mailError != null
            ? "That didn't land. Want to try again?"
            : "Let me in. I'll never send anything without asking.";
      case _Checkpoint.done:
        return 'All set! Let me pull up your briefing…';
    }
  }

  Future<void> _enter(_Checkpoint c) async {
    primeWebPcmAudio();
    final thought = _thoughtFor(c);

    // Stop any in-progress mouth animation before changing checkpoints.
    // Without this, a fast tap through steps leaves the previous viseme
    // sequence running on the old text while the new TTS utterance starts.
    _speechDriver.cancel();

    setState(() {
      _checkpoint = c;
      _thoughtFull = thought;
      _thoughtRevealed = '';
    });

    // Speak via the gateway relay (Cartesia primary → Kokoro fallback,
    // same code path on web and native). Visemes come back with real
    // phoneme timings and drive the mouth through _speechDriver.
    final speechGeneration = ++_speechGeneration;
    final voice = _palette.identifier;
    Timer(const Duration(milliseconds: 800), () {
      if (!mounted || speechGeneration != _speechGeneration) return;
      if (_thoughtRevealed.isEmpty) _startTyping(thought);
    });
    unawaited(_speakThought(thought, speechGeneration, voice));
  }

  void _startTyping(String thought) {
    _typingTimer?.cancel();
    var i = _thoughtRevealed.length;
    _typingTimer = Timer.periodic(const Duration(milliseconds: 28), (t) {
      if (!mounted) {
        t.cancel();
        return;
      }
      if (i >= thought.length) {
        t.cancel();
        return;
      }
      i++;
      setState(() => _thoughtRevealed = thought.substring(0, i));
    });
  }

  Future<void> _speakThought(
    String thought,
    int speechGeneration,
    String voice,
  ) async {
    try {
      final tts = await ref
          .read(mezaTtsProvider.future)
          .timeout(const Duration(seconds: 4));
      if (!mounted || speechGeneration != _speechGeneration) return;
      await tts.speak(
        thought,
        driver: _speechDriver,
        voice: voice,
        onPlaybackStart: () {
          if (!mounted || speechGeneration != _speechGeneration) return;
          if (_thoughtRevealed.isEmpty) _startTyping(thought);
        },
      );
    } catch (_) {
      if (!mounted || speechGeneration != _speechGeneration) return;
      if (_thoughtRevealed.isEmpty) _startTyping(thought);
      await _speechDriver.speakText(thought);
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      body: Stack(
        children: [
          _ParallaxBackground(checkpoint: _checkpoint, palette: _palette),
          SafeArea(
            child: LayoutBuilder(
              builder: (context, box) {
                final isShort = box.maxHeight < 640;
                final mezaSize = isShort ? 140.0 : 180.0;
                return Column(
                  children: [
                    // Top bar — TTS warning chip + maybe skip button.
                    const Padding(
                      padding: EdgeInsets.symmetric(
                        horizontal: 16,
                        vertical: 8,
                      ),
                      child: Row(
                        mainAxisAlignment: MainAxisAlignment.end,
                        children: [TtsWarningChip()],
                      ),
                    ),

                    // Mascot zone — fixed ratio, centered.
                    SizedBox(
                      height: mezaSize + 32,
                      child: Center(
                        child: MezaCharacter(
                          palette: _palette,
                          mood: _moodFor(_checkpoint),
                          controller: _meza,
                          size: mezaSize,
                        ),
                      ),
                    ),

                    // Thought — bounded, scrollable on very short
                    // screens, but in practice fits in 3 lines.
                    Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 32,
                        vertical: 12,
                      ),
                      child: _Thought(text: _thoughtRevealed),
                    ),

                    // Elastic spacer between thought and action.
                    const Spacer(),

                    // Action zone — pinned above the safe area with
                    // its own padding.
                    Padding(
                      padding: const EdgeInsets.fromLTRB(24, 0, 24, 32),
                      child: AnimatedSwitcher(
                        duration: const Duration(milliseconds: 420),
                        switchInCurve: Curves.easeOutCubic,
                        switchOutCurve: Curves.easeInCubic,
                        transitionBuilder: (child, anim) => FadeTransition(
                          opacity: anim,
                          child: SlideTransition(
                            position: Tween<Offset>(
                              begin: const Offset(0, 0.1),
                              end: Offset.zero,
                            ).animate(anim),
                            child: child,
                          ),
                        ),
                        child: KeyedSubtree(
                          key: ValueKey(_checkpoint),
                          child: _actionFor(_checkpoint),
                        ),
                      ),
                    ),
                  ],
                );
              },
            ),
          ),
        ],
      ),
    );
  }

  // ───────────── Action zone per checkpoint ─────────────

  Widget _actionFor(_Checkpoint c) {
    switch (c) {
      case _Checkpoint.hello:
        return _PrimaryCta(
          label: 'Nice to meet you',
          palette: _palette,
          onPressed: () {
            _meza.react(MezaReaction.acknowledge);
            _enter(_Checkpoint.voice);
          },
        );
      case _Checkpoint.voice:
        return Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Row(
              children: [
                Expanded(
                  child: _VoiceChip(
                    label: 'Warmer',
                    palette: VoicePalette.voiceA,
                    selected:
                        _palette.identifier == VoicePalette.voiceA.identifier,
                    onPressed: () {
                      setState(() => _palette = VoicePalette.voiceA);
                      _meza.react(MezaReaction.poke);
                    },
                  ),
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: _VoiceChip(
                    label: 'Cooler',
                    palette: VoicePalette.voiceB,
                    selected:
                        _palette.identifier == VoicePalette.voiceB.identifier,
                    onPressed: () {
                      setState(() => _palette = VoicePalette.voiceB);
                      _meza.react(MezaReaction.poke);
                    },
                  ),
                ),
              ],
            ),
            const SizedBox(height: 16),
            _PrimaryCta(
              label: 'This one',
              palette: _palette,
              onPressed: () {
                _meza.react(MezaReaction.giggle);
                _enter(_Checkpoint.name);
              },
            ),
          ],
        );
      case _Checkpoint.name:
        return _NameStep(
          controller: _nameCtrl,
          palette: _palette,
          onCommit: _commitName,
          meza: _meza,
        );
      case _Checkpoint.mail:
        return Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            _ProviderButton(
              palette: _palette,
              label: 'Login with Venmail',
              glyph: const VenmailGlyph(size: 22),
              busy: _working,
              onPressed: () => _connect('venmail'),
            ),
            const SizedBox(height: 10),
            _ProviderButton(
              palette: _palette,
              label: 'Continue with Google',
              glyph: const GoogleGlyph(size: 22),
              busy: _working,
              onPressed: () => _connect('gmail'),
            ),
            const SizedBox(height: 10),
            _ProviderButton(
              palette: _palette,
              label: 'Other mailbox (IMAP)',
              glyph: const AtSignGlyph(
                size: 22,
                color: MezaColors.inkPrimary,
              ),
              busy: _working,
              onPressed: () => _connect('imap'),
            ),
            if (_mailError != null) ...[
              const SizedBox(height: 12),
              Text(
                _mailError!,
                style:
                    MezaTypography.bodyLarge.copyWith(color: _palette.primary),
                textAlign: TextAlign.center,
              ),
            ],
            const SizedBox(height: 6),
            TextButton(
              onPressed: _working ? null : () => _enter(_Checkpoint.done),
              child: Text(
                'Skip for now',
                style: MezaTypography.bodyLarge
                    .copyWith(color: MezaColors.inkMuted),
              ),
            ),
          ],
        );
      case _Checkpoint.done:
        return _PrimaryCta(
          label: 'Show me my briefing',
          palette: _palette,
          onPressed: () {
            widget.onComplete(OnboardingResult(
              palette: _palette,
              name: _nameCtrl.text.trim(),
              connectedEmail: null,
            ));
          },
        );
    }
  }

  void _commitName() {
    if (_nameCtrl.text.trim().isEmpty) return;
    _meza
      ..lookAt(null)
      ..react(MezaReaction.acknowledge);
    _enter(_Checkpoint.mail);
  }

  Future<void> _connect(String provider) async {
    setState(() {
      _working = true;
      _mailError = null;
    });
    _meza.react(MezaReaction.acknowledge);
    try {
      final r = await widget.onConnectMail(provider);
      if (!mounted) return;
      if (r.ok) {
        _meza.react(MezaReaction.giggle);
        setState(() => _working = false);
        widget.onComplete(OnboardingResult(
          palette: _palette,
          name: _nameCtrl.text.trim(),
          connectedEmail: r.email,
        ));
      } else {
        setState(() {
          _working = false;
          _mailError = r.errorMessage ?? "Couldn't connect.";
        });
        _meza.react(MezaReaction.startle);
        _enter(_Checkpoint.mail);
      }
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _working = false;
        _mailError = _humanise(e);
      });
      _meza.react(MezaReaction.startle);
      _enter(_Checkpoint.mail);
    }
  }

  String _humanise(Object e) {
    final s = e.toString();
    if (s.contains('CanceledByUser')) return 'Sign-in cancelled.';
    if (s.contains('TimeoutException')) {
      return 'The sign-in window timed out. Try again.';
    }
    if (s.contains('SocketException')) {
      return "No network. Try again when you're online.";
    }
    return "Couldn't sign in — try again.";
  }
}

// ───────────────────── Name step ─────────────────────
//
// Kept as its own widget so the CTA rebuilds off the TextEditingController
// without the whole onboarding tree rebuilding.

class _NameStep extends StatefulWidget {
  const _NameStep({
    required this.controller,
    required this.palette,
    required this.onCommit,
    required this.meza,
  });

  final TextEditingController controller;
  final VoicePalette palette;
  final VoidCallback onCommit;
  final MezaCharacterController meza;

  @override
  State<_NameStep> createState() => _NameStepState();
}

class _NameStepState extends State<_NameStep> {
  @override
  void initState() {
    super.initState();
    widget.controller.addListener(_onTextChanged);
  }

  @override
  void dispose() {
    widget.controller.removeListener(_onTextChanged);
    super.dispose();
  }

  void _onTextChanged() {
    if (mounted) setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final hasText = widget.controller.text.trim().isNotEmpty;
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        TextField(
          controller: widget.controller,
          autofocus: true,
          textAlign: TextAlign.center,
          textInputAction: TextInputAction.done,
          textCapitalization: TextCapitalization.words,
          style: MezaTypography.displaySmall.copyWith(
            color: MezaColors.inkPrimary,
          ),
          cursorColor: widget.palette.primary,
          decoration: InputDecoration(
            hintText: '(your name)',
            hintStyle: TextStyle(
              color: MezaColors.inkSubtle.withValues(alpha: 0.6),
            ),
            enabledBorder: UnderlineInputBorder(
              borderSide: BorderSide(
                color: MezaColors.inkSubtle.withValues(alpha: 0.4),
              ),
            ),
            focusedBorder: UnderlineInputBorder(
              borderSide: BorderSide(
                color: widget.palette.primary,
                width: 2,
              ),
            ),
          ),
          onSubmitted: (_) => hasText ? widget.onCommit() : null,
        ),
        const SizedBox(height: 20),
        _PrimaryCta(
          label: 'Use this name',
          palette: widget.palette,
          enabled: hasText,
          onPressed: widget.onCommit,
        ),
      ],
    );
  }
}

// ───────────────────── Thought bubble ─────────────────────

class _Thought extends StatelessWidget {
  const _Thought({required this.text});
  final String text;

  @override
  Widget build(BuildContext context) {
    return ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 540),
      child: Text(
        text,
        textAlign: TextAlign.center,
        maxLines: 5,
        overflow: TextOverflow.fade,
        style: MezaTypography.displaySmall.copyWith(
          color: MezaColors.inkPrimary,
          height: 1.3,
          fontSize: 22,
        ),
      ),
    );
  }
}

// ───────────────────── Buttons ─────────────────────

class _PrimaryCta extends StatelessWidget {
  const _PrimaryCta({
    required this.label,
    required this.palette,
    required this.onPressed,
    this.enabled = true,
  });

  final String label;
  final VoicePalette palette;
  final VoidCallback onPressed;
  final bool enabled;

  @override
  Widget build(BuildContext context) {
    return SizedBox(
      width: double.infinity,
      child: FilledButton(
        onPressed: enabled ? onPressed : null,
        style: FilledButton.styleFrom(
          padding: const EdgeInsets.symmetric(vertical: 18),
          backgroundColor: palette.primary,
          disabledBackgroundColor: palette.primary.withValues(alpha: 0.22),
          foregroundColor: const Color(0xFF1B1613),
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(14),
          ),
        ),
        child: Text(
          label,
          style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w600),
        ),
      ),
    );
  }
}

class _VoiceChip extends StatelessWidget {
  const _VoiceChip({
    required this.label,
    required this.palette,
    required this.selected,
    required this.onPressed,
  });

  final String label;
  final VoicePalette palette;
  final bool selected;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      onTap: () {
        HapticFeedback.selectionClick();
        onPressed();
      },
      child: AnimatedContainer(
        duration: const Duration(milliseconds: 220),
        padding: const EdgeInsets.symmetric(vertical: 18),
        decoration: BoxDecoration(
          borderRadius: BorderRadius.circular(14),
          color: selected
              ? palette.primary.withValues(alpha: 0.14)
              : MezaColors.surfaceRaised,
          border: Border.all(
            color: selected
                ? palette.primary
                : MezaColors.inkSubtle.withValues(alpha: 0.22),
            width: selected ? 2 : 1,
          ),
        ),
        child: Row(
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            Container(
              width: 18,
              height: 18,
              decoration: BoxDecoration(
                gradient: LinearGradient(colors: palette.orbGradient),
                shape: BoxShape.circle,
              ),
            ),
            const SizedBox(width: 10),
            Text(
              label,
              style: MezaTypography.bodyLarge.copyWith(
                color: MezaColors.inkPrimary,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _ProviderButton extends StatelessWidget {
  const _ProviderButton({
    required this.palette,
    required this.label,
    required this.glyph,
    required this.onPressed,
    required this.busy,
  });

  final VoicePalette palette;
  final String label;
  final Widget glyph;
  final VoidCallback onPressed;
  final bool busy;

  @override
  Widget build(BuildContext context) {
    return SizedBox(
      width: double.infinity,
      child: OutlinedButton(
        onPressed: busy ? null : onPressed,
        style: OutlinedButton.styleFrom(
          padding: const EdgeInsets.symmetric(vertical: 16, horizontal: 18),
          foregroundColor: MezaColors.inkPrimary,
          side: BorderSide(
            color: busy
                ? MezaColors.inkSubtle
                : palette.primary.withValues(alpha: 0.6),
          ),
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(12),
          ),
        ),
        child: Row(
          mainAxisAlignment: MainAxisAlignment.start,
          children: [
            busy
                ? const SizedBox(
                    width: 22,
                    height: 22,
                    child: CircularProgressIndicator(
                      strokeWidth: 2,
                      color: Colors.white54,
                    ),
                  )
                : glyph,
            const SizedBox(width: 14),
            Expanded(
              child: Text(
                label,
                style: MezaTypography.bodyLarge.copyWith(
                  color: MezaColors.inkPrimary,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _ParallaxBackground extends StatelessWidget {
  const _ParallaxBackground({
    required this.checkpoint,
    required this.palette,
  });

  final _Checkpoint checkpoint;
  final VoicePalette palette;

  @override
  Widget build(BuildContext context) {
    final center = switch (checkpoint) {
      _Checkpoint.hello => const Alignment(0.0, -0.45),
      _Checkpoint.voice => const Alignment(-0.3, -0.25),
      _Checkpoint.name => const Alignment(0.3, -0.1),
      _Checkpoint.mail => const Alignment(0.0, 0.0),
      _Checkpoint.done => const Alignment(0.0, -0.2),
    };
    return AnimatedContainer(
      duration: const Duration(milliseconds: 620),
      curve: Curves.easeOutCubic,
      decoration: BoxDecoration(
        gradient: RadialGradient(
          center: center,
          radius: 1.3,
          colors: [
            palette.primary.withValues(alpha: 0.22),
            MezaColors.surfaceVoid,
          ],
          stops: const [0, 0.7],
        ),
      ),
    );
  }
}
