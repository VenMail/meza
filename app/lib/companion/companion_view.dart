// CompanionView — the single root surface of Mezaam.
//
// Speech-first UI contract:
//   • Hold the mic button → recording starts, character shifts to
//     MezaMood.listening and bobs with VAD amplitude.
//   • Release → pipeline transcribes + classifies; character shifts to
//     MezaMood.thinking with a gentle processing pulse.
//   • Intent emitted → onIntent fires, character returns to idle.
//   • If TTS fires from outside, pass speaking=true via the controller
//     (character shifts to MezaMood.excited + spring bounce).
//
// Text fallback: long-press the character to open the keyboard input.
// Both paths funnel through [onIntent] / [onTextSubmit].
//
// Eye tracking: on web/desktop, the character's gaze follows the cursor
// anywhere on screen. On mobile, VAD amplitude steers the gaze slightly
// downward during listening (as if looking at the user's mouth).
//
// Always-on mic: long-press the mic button to enter always-listening
// mode. The character shows a big pulsing halo, pupils brighten, and
// recording auto-restarts after each utterance.

import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../api/providers.dart';
import '../audio/barge_in.dart';
import '../design/tokens.dart';
import '../intent/intent_model.dart';
import '../privacy/privacy_light.dart';
import '../stt/stt_pipeline.dart';
import '../tts/meza_tts.dart';
import 'caption_surface.dart';
import 'meza_character.dart';

class CompanionView extends ConsumerStatefulWidget {
  const CompanionView({
    super.key,
    required this.voicePalette,
    this.onTextSubmit,
    this.onIntent,
    this.initialPrivacy = PrivacyLightState.justBetweenUs,
    this.captions,
  });

  final VoicePalette voicePalette;

  /// Called when the user submits via the text fallback.
  final ValueChanged<String>? onTextSubmit;

  /// Called when the STT pipeline resolves an intent.
  final ValueChanged<MezaIntent>? onIntent;

  final PrivacyLightState initialPrivacy;

  /// Optional captions to show below the character.
  final List<CaptionLine>? captions;

  @override
  ConsumerState<CompanionView> createState() => _CompanionViewState();
}

class _CompanionViewState extends ConsumerState<CompanionView>
    with TickerProviderStateMixin {
  final _charCtrl = MezaCharacterController();
  late final SttPipeline _pipeline;

  StreamSubscription<SttPipelineState>? _stateSub;
  StreamSubscription<MezaIntent>? _intentSub;

  MezaMood _mood = MezaMood.idle;
  String? _contextLabel;
  bool _isRecording = false;

  // Always-on listening mode.
  bool _alwaysListening = false;
  late final AnimationController _haloAnim;

  // GlobalKey for converting screen cursor coords → character-local coords.
  final _charKey = GlobalKey();

  // Text-input fallback
  final _textCtrl = TextEditingController();
  bool _showTextInput = false;

  // Live partial transcript for the caption area.
  String _partialText = '';
  bool _hapticPartialFired = false;

  final _bargeIn = BargeInDetector();

  // ── Lifecycle ────────────────────────────────────────────────────

  @override
  void initState() {
    super.initState();
    final baseUrl = ref.read(gatewayBaseUrlProvider);
    _pipeline = SttPipeline(gatewayBaseUrl: baseUrl);
    _stateSub = _pipeline.stateStream.listen(_onPipelineState);
    _intentSub = _pipeline.intentStream.listen(_onIntent);

    _haloAnim = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 1400),
    );
  }

  @override
  void dispose() {
    _stateSub?.cancel();
    _intentSub?.cancel();
    _pipeline.dispose();
    _bargeIn.dispose();
    _charCtrl.dispose();
    _textCtrl.dispose();
    _haloAnim.dispose();
    super.dispose();
  }

  // ── Pipeline callbacks ───────────────────────────────────────────

  void _onPipelineState(SttPipelineState s) {
    if (!mounted) return;
    // Haptic on first partial — subtle confirmation that Meza heard us.
    if (s.partialTranscript.isNotEmpty && !_hapticPartialFired) {
      _hapticPartialFired = true;
      if (!kIsWeb) HapticFeedback.lightImpact();
    }
    setState(() {
      _contextLabel = s.contextLabel;
      _partialText = s.partialTranscript;
      switch (s.phase) {
        case SttPhase.idle:
          _mood = MezaMood.idle;
          _charCtrl.setVadAmplitude(0.0);
          _charCtrl.setProcessing(false);
          _partialText = '';
          _hapticPartialFired = false;
          if (_alwaysListening) {
            Future<void>.delayed(const Duration(milliseconds: 350), () {
              if (mounted && _alwaysListening) _startRecording();
            });
          }
        case SttPhase.listening:
          _mood = MezaMood.listening;
          _charCtrl.setVadAmplitude(s.amplitude);
          _charCtrl.setProcessing(false);
        case SttPhase.processing:
          _mood = MezaMood.thinking;
          _charCtrl.setVadAmplitude(0.0);
          _charCtrl.setProcessing(true);
      }
    });
  }

  void _onIntent(MezaIntent intent) {
    // Mood snaps back to idle via the pipeline state stream; just forward.
    if (!kIsWeb) HapticFeedback.mediumImpact();
    widget.onIntent?.call(intent);
  }

  // ── Barge-in ──────────────────────────────────────────────────────
  //
  // Call [armBargeIn] when Meza starts speaking; the detector listens
  // for the user's voice and fires [_onBargeInFired] to halt TTS and
  // open the mic. Call [disarmBargeIn] when TTS finishes naturally.

  Future<void> armBargeIn() async {
    await _bargeIn.start(_onBargeInFired);
  }

  Future<void> disarmBargeIn() async {
    await _bargeIn.stop();
  }

  void _onBargeInFired() {
    if (!mounted) return;
    final tts = ref.read(mezaTtsProvider).valueOrNull;
    tts?.stop();
    if (!kIsWeb) HapticFeedback.mediumImpact();
    _startRecording();
  }

  // ── Mic button gestures ──────────────────────────────────────────

  void _startRecording() {
    if (_pipeline.currentState.phase != SttPhase.idle) return;
    if (!kIsWeb) HapticFeedback.selectionClick();
    setState(() => _isRecording = true);
    _pipeline.recordStart();
  }

  void _stopRecording() {
    if (!_isRecording) return;
    setState(() => _isRecording = false);
    _pipeline.recordStop();
  }

  void _cancelRecording() {
    if (!_isRecording) return;
    setState(() => _isRecording = false);
    _pipeline.cancel();
  }

  // ── Always-on mode ───────────────────────────────────────────────

  void _toggleAlwaysListening() {
    final next = !_alwaysListening;
    setState(() => _alwaysListening = next);
    _charCtrl.setAlwaysListening(next);
    if (next) {
      _haloAnim.repeat(reverse: true);
      if (!kIsWeb) HapticFeedback.heavyImpact();
      _startRecording();
    } else {
      _haloAnim.animateTo(0.0,
          duration: const Duration(milliseconds: 400),
          curve: Curves.easeOut);
      if (!kIsWeb) HapticFeedback.selectionClick();
      _stopRecording();
    }
  }

  // ── Eye tracking (cursor → lookAt) ──────────────────────────────

  void _onMouseHover(PointerHoverEvent e) {
    _pointGazeAt(e.position);
  }

  void _onMouseExit(PointerExitEvent _) {
    _charCtrl.lookAt(null);
  }

  /// Touch gaze — on mobile there is no hover, so the character follows
  /// the active pointer during a drag. A single tap also nudges the
  /// gaze so the eyes feel reactive on a first touch, then release.
  void _onTouchMove(Offset globalPosition) {
    _pointGazeAt(globalPosition);
  }

  void _onTouchEnd() {
    // Settle back to the centred gaze after the finger lifts so the
    // character doesn't appear "stuck" staring at the last touched point.
    _charCtrl.lookAt(null);
  }

  void _pointGazeAt(Offset globalPosition) {
    final rb = _charKey.currentContext?.findRenderObject() as RenderBox?;
    if (rb == null) return;
    final local = rb.globalToLocal(globalPosition);
    _charCtrl.lookAt(local);
  }

  // ── Build ────────────────────────────────────────────────────────

  static const double _charSize = 220;

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      body: SafeArea(
        child: Stack(
          children: [
            // Privacy light — top-left, always visible.
            Positioned(
              top: 16,
              left: 20,
              child: PrivacyLight(
                state: widget.initialPrivacy,
                onTap: () =>
                    _showPrivacyDetail(context, widget.initialPrivacy),
              ),
            ),

            // Main layout: character centred, mic button pinned bottom.
            Column(
              children: [
                Expanded(
                  // MouseRegion covers hover on desktop/web; the
                  // GestureDetector below layers touch-drag gaze for
                  // mobile (no hover events on touch screens).
                  child: MouseRegion(
                    onHover: _onMouseHover,
                    onExit: _onMouseExit,
                    child: GestureDetector(
                      behavior: HitTestBehavior.translucent,
                      onPanDown: (d) => _onTouchMove(d.globalPosition),
                      onPanUpdate: (d) => _onTouchMove(d.globalPosition),
                      onPanEnd: (_) => _onTouchEnd(),
                      onPanCancel: _onTouchEnd,
                      onTapDown: (d) => _onTouchMove(d.globalPosition),
                      onTapUp: (_) => _onTouchEnd(),
                      onTapCancel: _onTouchEnd,
                      child: Center(
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          // Character — long-press opens text fallback.
                          // Outer Stack adds the pulsing halo in always-on mode.
                          Stack(
                            alignment: Alignment.center,
                            children: [
                              // Big halo pulse (always-on mode).
                              AnimatedBuilder(
                                animation: _haloAnim,
                                builder: (_, __) {
                                  if (!_alwaysListening &&
                                      _haloAnim.value == 0.0) {
                                    return const SizedBox.shrink();
                                  }
                                  final scale =
                                      1.0 + _haloAnim.value * 0.22;
                                  final opacity =
                                      (_alwaysListening ? 0.14 : 0.0) +
                                          _haloAnim.value * 0.10;
                                  return Container(
                                    width: _charSize * scale,
                                    height: _charSize * scale,
                                    decoration: BoxDecoration(
                                      shape: BoxShape.circle,
                                      color: widget.voicePalette.primary
                                          .withValues(alpha: opacity),
                                    ),
                                  );
                                },
                              ),

                              // Character.
                              GestureDetector(
                                onLongPress: _toggleTextInput,
                                child: MezaCharacter(
                                  key: _charKey,
                                  palette: widget.voicePalette,
                                  mood: _mood,
                                  size: _charSize,
                                  controller: _charCtrl,
                                  interactive: false,
                                ),
                              ),
                            ],
                          ),

                          const SizedBox(height: 16),

                          // Live partial caption (listening) OR context label
                          // ("thinking…" / "looking it up…"). Partials update
                          // as the relay streams Speechmatics/Deepgram
                          // interim results.
                          AnimatedSwitcher(
                            duration: const Duration(milliseconds: 200),
                            child: _partialText.trim().isNotEmpty
                                ? _PartialCaption(
                                    key: const ValueKey('partial'),
                                    text: _partialText,
                                  )
                                : _contextLabel != null
                                    ? _ContextLabel(
                                        key: ValueKey(_contextLabel),
                                        label: _contextLabel!,
                                      )
                                    : const SizedBox(height: 20),
                          ),

                          // Optional captions below.
                          if (widget.captions != null) ...[
                            const SizedBox(height: 12),
                            Padding(
                              padding:
                                  const EdgeInsets.symmetric(horizontal: 24),
                              child: CaptionSurface(lines: widget.captions),
                            ),
                          ],
                        ],
                      ),
                    ),
                    ),
                  ),
                ),

                // Mic button — hold to record, long-press to toggle always-on.
                Padding(
                  padding: const EdgeInsets.only(bottom: 52),
                  child: GestureDetector(
                    onLongPress: _toggleAlwaysListening,
                    child: Listener(
                      onPointerDown: (_) {
                        if (!_alwaysListening) _startRecording();
                      },
                      onPointerUp: (_) {
                        if (!_alwaysListening) _stopRecording();
                      },
                      onPointerCancel: (_) {
                        if (!_alwaysListening) _cancelRecording();
                      },
                      child: _MicButton(
                        isRecording: _isRecording || _alwaysListening,
                        isProcessing:
                            _pipeline.currentState.phase ==
                            SttPhase.processing,
                        palette: widget.voicePalette,
                        isAlwaysOn: _alwaysListening,
                      ),
                    ),
                  ),
                ),
              ],
            ),

            // Text-input fallback overlay.
            if (_showTextInput) _buildTextInputOverlay(),
          ],
        ),
      ),
    );
  }

  // ── Text input fallback ──────────────────────────────────────────

  Widget _buildTextInputOverlay() {
    return Container(
      color: MezaColors.surfaceVoid.withValues(alpha: 0.92),
      child: Center(
        child: Padding(
          padding: const EdgeInsets.all(32),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(
                'What would you like to say?',
                style: MezaTypography.bodyLarge.copyWith(
                  color: MezaColors.inkPrimary,
                ),
              ),
              const SizedBox(height: 16),
              TextField(
                controller: _textCtrl,
                autofocus: true,
                style: MezaTypography.bodyLarge
                    .copyWith(color: MezaColors.inkPrimary),
                decoration: InputDecoration(
                  hintText: 'Type your message…',
                  hintStyle: MezaTypography.bodyLarge
                      .copyWith(color: MezaColors.inkSubtle),
                  filled: true,
                  fillColor: MezaColors.surfaceRaised,
                  border: OutlineInputBorder(
                    borderRadius: BorderRadius.circular(12),
                    borderSide: BorderSide.none,
                  ),
                ),
                onSubmitted: (text) {
                  widget.onTextSubmit?.call(text);
                  _textCtrl.clear();
                  _toggleTextInput();
                },
              ),
              const SizedBox(height: 16),
              Row(
                mainAxisAlignment: MainAxisAlignment.end,
                children: [
                  TextButton(
                    onPressed: _toggleTextInput,
                    child: Text(
                      'Cancel',
                      style: MezaTypography.labelLarge
                          .copyWith(color: MezaColors.inkMuted),
                    ),
                  ),
                  const SizedBox(width: 8),
                  ElevatedButton(
                    onPressed: () {
                      final text = _textCtrl.text;
                      if (text.isNotEmpty) {
                        widget.onTextSubmit?.call(text);
                        _textCtrl.clear();
                      }
                      _toggleTextInput();
                    },
                    style: ElevatedButton.styleFrom(
                      backgroundColor: MezaColors.accentEmerald,
                      foregroundColor: MezaColors.surfaceVoid,
                    ),
                    child: const Text('Send'),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }

  void _toggleTextInput() =>
      setState(() => _showTextInput = !_showTextInput);

  void _showPrivacyDetail(BuildContext context, PrivacyLightState state) {
    showModalBottomSheet(
      context: context,
      backgroundColor: Colors.transparent,
      builder: (_) => PrivacyDetail(state: state),
    );
  }
}

// ── Context label ─────────────────────────────────────────────────────────────

class _ContextLabel extends StatelessWidget {
  const _ContextLabel({super.key, required this.label});
  final String label;

  @override
  Widget build(BuildContext context) {
    return Text(
      label,
      style: MezaTypography.labelLarge.copyWith(
        color: MezaColors.inkMuted,
        letterSpacing: 0.5,
      ),
    );
  }
}

class _PartialCaption extends StatelessWidget {
  const _PartialCaption({super.key, required this.text});
  final String text;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 24),
      child: Text(
        text,
        textAlign: TextAlign.center,
        maxLines: 3,
        overflow: TextOverflow.ellipsis,
        style: MezaTypography.bodyLarge.copyWith(
          color: MezaColors.inkPrimary.withValues(alpha: 0.85),
          height: 1.3,
        ),
      ),
    );
  }
}

// ── Mic button ────────────────────────────────────────────────────────────────

class _MicButton extends StatefulWidget {
  const _MicButton({
    required this.isRecording,
    required this.isProcessing,
    required this.palette,
    this.isAlwaysOn = false,
  });

  final bool isRecording;
  final bool isProcessing;
  final VoicePalette palette;

  /// True when always-on mode is active. Shows distinct colour + icon.
  final bool isAlwaysOn;

  @override
  State<_MicButton> createState() => _MicButtonState();
}

class _MicButtonState extends State<_MicButton>
    with SingleTickerProviderStateMixin {
  late final AnimationController _pulse;

  @override
  void initState() {
    super.initState();
    _pulse = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 900),
    );
  }

  @override
  void didUpdateWidget(covariant _MicButton old) {
    super.didUpdateWidget(old);
    if (widget.isRecording && !old.isRecording) {
      _pulse.repeat(reverse: true);
    } else if (!widget.isRecording && old.isRecording) {
      _pulse.animateTo(0.0, duration: const Duration(milliseconds: 300));
    }
  }

  @override
  void dispose() {
    _pulse.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final isActive = widget.isRecording;
    final isProcessing = widget.isProcessing;
    final isAlwaysOn = widget.isAlwaysOn;

    // Always-on uses emerald accent; regular recording uses ember.
    final activeColor = isAlwaysOn
        ? MezaColors.accentEmerald
        : MezaColors.accentEmber;

    return AnimatedBuilder(
      animation: _pulse,
      builder: (_, __) {
        // Pulsing outer ring while recording / always-on.
        // Always-on ring is slightly larger.
        final ringRadius = isActive
            ? (isAlwaysOn ? 50.0 : 44.0) +
                Curves.easeInOutSine.transform(_pulse.value) *
                    (isAlwaysOn ? 12.0 : 8.0)
            : 0.0;
        final ringOpacity = isActive
            ? (isAlwaysOn ? 0.18 : 0.22) *
                (1.0 - _pulse.value * 0.3)
            : 0.0;

        return SizedBox(
          width: 96,
          height: 96,
          child: Stack(
            alignment: Alignment.center,
            children: [
              // Glow ring (recording / always-on).
              if (isActive)
                Container(
                  width: ringRadius * 2,
                  height: ringRadius * 2,
                  decoration: BoxDecoration(
                    shape: BoxShape.circle,
                    color: activeColor.withValues(alpha: ringOpacity),
                  ),
                ),

              // Button body.
              AnimatedContainer(
                duration: const Duration(milliseconds: 200),
                width: isActive ? 72 : 64,
                height: isActive ? 72 : 64,
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  color: isProcessing
                      ? MezaColors.surfaceRaised
                      : isActive
                          ? activeColor
                          : MezaColors.surfaceRaised,
                  boxShadow: isActive
                      ? [
                          BoxShadow(
                            color: activeColor.withValues(alpha: 0.35),
                            blurRadius: 16,
                            spreadRadius: 2,
                          )
                        ]
                      : null,
                ),
                child: isProcessing
                    ? const _ProcessingSpinner()
                    : Icon(
                        isAlwaysOn
                            ? Icons.hearing
                            : (isActive ? Icons.mic : Icons.mic_none),
                        color: isActive
                            ? MezaColors.surfaceVoid
                            : MezaColors.inkMuted,
                        size: isActive ? 30 : 26,
                      ),
              ),
            ],
          ),
        );
      },
    );
  }
}

// Tiny circular progress indicator shown during STT processing.
class _ProcessingSpinner extends StatelessWidget {
  const _ProcessingSpinner();

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.all(18),
      child: CircularProgressIndicator(
        strokeWidth: 2,
        color: MezaColors.inkMuted,
      ),
    );
  }
}
