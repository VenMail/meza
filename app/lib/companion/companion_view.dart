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

import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../design/tokens.dart';
import '../intent/intent_model.dart';
import '../privacy/privacy_light.dart';
import '../stt/stt_pipeline.dart';
import '../stt/web_stt_stub.dart'
    if (dart.library.html) '../stt/web_stt.dart';
import 'caption_surface.dart';
import 'meza_character.dart';

class CompanionView extends StatefulWidget {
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
  State<CompanionView> createState() => _CompanionViewState();
}

class _CompanionViewState extends State<CompanionView> {
  final _charCtrl = MezaCharacterController();
  late final SttPipeline _pipeline;

  StreamSubscription<SttPipelineState>? _stateSub;
  StreamSubscription<MezaIntent>? _intentSub;

  MezaMood _mood = MezaMood.idle;
  String? _contextLabel;
  bool _isRecording = false;

  // Web STT (Chrome Web Speech API) — only used on web.
  WebSttSession? _webStt;

  // Text-input fallback
  final _textCtrl = TextEditingController();
  bool _showTextInput = false;

  // ── Lifecycle ────────────────────────────────────────────────────

  @override
  void initState() {
    super.initState();
    _pipeline = SttPipeline();
    _stateSub = _pipeline.stateStream.listen(_onPipelineState);
    _intentSub = _pipeline.intentStream.listen(_onIntent);

    // On web, prepare the Web Speech API session.
    if (kIsWeb && isSpeechRecognitionSupported) {
      _webStt = WebSttSession(
        onInterimResult: (t) {
          // Show interim text as a caption hint while speaking.
          if (mounted) setState(() => _contextLabel = t);
        },
        onFinalResult: (transcript) {
          if (transcript.isNotEmpty) {
            _pipeline.submitTranscript(transcript);
          } else {
            _pipeline.submitTranscript('');
          }
          if (mounted) setState(() => _isRecording = false);
        },
      );
    }
  }

  @override
  void dispose() {
    _stateSub?.cancel();
    _intentSub?.cancel();
    _pipeline.dispose();
    _webStt?.dispose();
    _charCtrl.dispose();
    _textCtrl.dispose();
    super.dispose();
  }

  // ── Pipeline callbacks ───────────────────────────────────────────

  void _onPipelineState(SttPipelineState s) {
    if (!mounted) return;
    setState(() {
      _contextLabel = s.contextLabel;
      switch (s.phase) {
        case SttPhase.idle:
          _mood = MezaMood.idle;
          _charCtrl.setVadAmplitude(0.0);
          _charCtrl.setProcessing(false);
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
    widget.onIntent?.call(intent);
  }

  // ── Mic button gestures ──────────────────────────────────────────

  void _startRecording() {
    if (_pipeline.currentState.phase != SttPhase.idle) return;
    if (!kIsWeb) HapticFeedback.selectionClick();
    setState(() => _isRecording = true);

    if (kIsWeb && _webStt != null) {
      // Web: use Chrome's Web Speech API — no native audio recording.
      _pipeline.submitTranscript(''); // push to listening state
      _webStt!.start();
      // Also push the pipeline into a visible listening state.
      setState(() => _mood = MezaMood.listening);
    } else {
      _pipeline.recordStart();
    }
  }

  void _stopRecording() {
    if (!_isRecording) return;

    if (kIsWeb && _webStt != null) {
      // Stop Web Speech API — onFinalResult callback (wired via onend)
      // is guaranteed to fire and drives state back to idle. Leave a
      // generous 5s safety fallback in case the browser misbehaves.
      _webStt!.stop();
      Future<void>.delayed(const Duration(seconds: 5)).then((_) {
        if (mounted && _isRecording) {
          setState(() { _isRecording = false; _mood = MezaMood.idle; });
        }
      });
    } else {
      setState(() => _isRecording = false);
      _pipeline.recordStop();
    }
  }

  void _cancelRecording() {
    if (!_isRecording) return;
    setState(() => _isRecording = false);
    if (kIsWeb && _webStt != null) {
      _webStt!.stop();
      setState(() => _mood = MezaMood.idle);
    } else {
      _pipeline.cancel();
    }
  }

  // ── Build ────────────────────────────────────────────────────────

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
                  child: Center(
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        // Character — long-press opens text fallback.
                        GestureDetector(
                          onLongPress: _toggleTextInput,
                          child: MezaCharacter(
                            palette: widget.voicePalette,
                            mood: _mood,
                            size: 220,
                            controller: _charCtrl,
                            interactive: false,
                          ),
                        ),

                        const SizedBox(height: 16),

                        // Context label ("thinking…" / "looking it up…").
                        AnimatedSwitcher(
                          duration: const Duration(milliseconds: 240),
                          child: _contextLabel != null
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

                // Mic button — hold to record.
                Padding(
                  padding: const EdgeInsets.only(bottom: 52),
                  child: Listener(
                    onPointerDown: (_) => _startRecording(),
                    onPointerUp: (_) => _stopRecording(),
                    onPointerCancel: (_) => _cancelRecording(),
                    child: _MicButton(
                      isRecording: _isRecording,
                      isProcessing:
                          _pipeline.currentState.phase ==
                          SttPhase.processing,
                      palette: widget.voicePalette,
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

// ── Mic button ────────────────────────────────────────────────────────────────

class _MicButton extends StatefulWidget {
  const _MicButton({
    required this.isRecording,
    required this.isProcessing,
    required this.palette,
  });

  final bool isRecording;
  final bool isProcessing;
  final VoicePalette palette;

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

    return AnimatedBuilder(
      animation: _pulse,
      builder: (_, __) {
        // Pulsing outer ring while recording.
        final ringRadius = isActive
            ? 44.0 + Curves.easeInOutSine.transform(_pulse.value) * 8.0
            : 0.0;
        final ringOpacity = isActive
            ? 0.22 * (1.0 - _pulse.value * 0.3)
            : 0.0;

        return SizedBox(
          width: 96,
          height: 96,
          child: Stack(
            alignment: Alignment.center,
            children: [
              // Glow ring (recording only).
              if (isActive)
                Container(
                  width: ringRadius * 2,
                  height: ringRadius * 2,
                  decoration: BoxDecoration(
                    shape: BoxShape.circle,
                    color: MezaColors.accentEmber
                        .withValues(alpha: ringOpacity),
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
                          ? MezaColors.accentEmber
                          : MezaColors.surfaceRaised,
                  boxShadow: isActive
                      ? [
                          BoxShadow(
                            color: MezaColors.accentEmber
                                .withValues(alpha: 0.35),
                            blurRadius: 16,
                            spreadRadius: 2,
                          )
                        ]
                      : null,
                ),
                child: isProcessing
                    ? const _ProcessingSpinner()
                    : Icon(
                        isActive ? Icons.mic : Icons.mic_none,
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
