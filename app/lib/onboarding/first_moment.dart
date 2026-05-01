import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../api/providers.dart';
import '../companion/avatar_field.dart' show AvatarState;
import '../companion/meza_character.dart';
import '../design/tokens.dart';
import '../stt/rt_stt_client.dart';

/// 60-second onboarding "wow" flow. Three steps:
///
///   1. Voice chosen (the caller already showed [VoicePicker]).
///   2. Capture one memory — a single warm prompt, one-tap voice
///      (or text fallback). No forms, no 10-step wizard.
///   3. First conversation beat — mic opens, Meza reflects the memory
///      back in one sentence. Wow.
///
/// The whole flow must fit in ~60 seconds or it's a failure (see
/// `docs/12-milestones.md` M5). We keep UI to the bare minimum and
/// rely on the companion's avatar field + caption surface to carry
/// presence.
class FirstMoment extends StatefulWidget {
  const FirstMoment({
    super.key,
    required this.voicePalette,
    required this.onFirstMemoryCaptured,
    required this.onComplete,
  });

  final VoicePalette voicePalette;

  /// Fired with the user's first memory text once captured. Parent
  /// posts it to `/v1/memory/capture` via the gateway client.
  final ValueChanged<String> onFirstMemoryCaptured;

  /// Fired when the full wow-flow finishes. Parent transitions to the
  /// companion view.
  final VoidCallback onComplete;

  @override
  State<FirstMoment> createState() => _FirstMomentState();
}

enum _Step {
  /// "Tell me about someone who matters to you."
  invite,

  /// User is actively typing / speaking.
  capturing,

  /// Meza reflects back.
  reflect,
}

class _FirstMomentState extends State<FirstMoment> {
  _Step _step = _Step.invite;
  final TextEditingController _controller = TextEditingController();
  String _captured = '';

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _startCapture() {
    setState(() => _step = _Step.capturing);
  }

  void _finishCapture() {
    final text = _controller.text.trim();
    if (text.isEmpty) {
      return;
    }
    setState(() {
      _captured = text;
      _step = _Step.reflect;
    });
    widget.onFirstMemoryCaptured(text);
    // Short reflection beat, then hand off to the companion.
    Future<void>.delayed(const Duration(seconds: 4)).then((_) {
      if (mounted) widget.onComplete();
    });
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: MezaColors.surfaceVoid,
      body: SafeArea(
        child: Padding(
          padding: const EdgeInsets.all(32),
          child: Column(
            children: [
              const SizedBox(height: 40),
              // Meza is the face of this moment — same character as
              // the onboarding journey, same mood vocabulary. We swap
              // moods to match the beat of the interaction.
              MezaCharacter(
                palette: widget.voicePalette,
                mood: _mezaMoodFor(_step),
                size: 160,
              ),
              const SizedBox(height: 40),
              Expanded(
                child: switch (_step) {
                  _Step.invite => _InvitePanel(onBegin: _startCapture),
                  _Step.capturing => _CapturePanel(
                      controller: _controller,
                      onSubmit: _finishCapture,
                    ),
                  _Step.reflect => _ReflectPanel(captured: _captured),
                },
              ),
            ],
          ),
        ),
      ),
    );
  }

  // ignore: unused_element
  static AvatarState _avatarStateFor(_Step step) {
    return switch (step) {
      _Step.invite => AvatarState.idle,
      _Step.capturing => AvatarState.listening,
      _Step.reflect => AvatarState.remembering,
    };
  }

  static MezaMood _mezaMoodFor(_Step step) {
    return switch (step) {
      _Step.invite => MezaMood.curious,
      _Step.capturing => MezaMood.focused,
      _Step.reflect => MezaMood.warm,
    };
  }
}

class _InvitePanel extends StatelessWidget {
  const _InvitePanel({required this.onBegin});

  final VoidCallback onBegin;

  @override
  Widget build(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          "tell me about someone who matters to you.",
          style: MezaTypography.memoryContent(
            size: 28,
            soft: MezaTypography.frauncesVerySoft,
            color: MezaColors.inkPrimary,
          ),
        ),
        const SizedBox(height: 12),
        Text(
          "just one thing. whatever's on your mind.",
          style: MezaTypography.bodyLarge.copyWith(color: MezaColors.inkMuted),
        ),
        const Spacer(),
        Center(
          child: ElevatedButton(
            onPressed: onBegin,
            style: ElevatedButton.styleFrom(
              backgroundColor: MezaColors.accentEmerald,
              foregroundColor: MezaColors.surfaceVoid,
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(999),
              ),
              padding: const EdgeInsets.symmetric(horizontal: 28, vertical: 14),
            ),
            child: const Text("i'm ready"),
          ),
        ),
      ],
    );
  }
}

class _CapturePanel extends ConsumerStatefulWidget {
  const _CapturePanel({
    required this.controller,
    required this.onSubmit,
  });

  final TextEditingController controller;
  final VoidCallback onSubmit;

  @override
  ConsumerState<_CapturePanel> createState() => _CapturePanelState();
}

enum _RecordState {
  idle,
  recording,
  transcribing,
}

class _CapturePanelState extends ConsumerState<_CapturePanel> {
  RtSttClient? _stt;
  StreamSubscription<SttEvent>? _sttSub;
  String _live = '';

  bool _micReady = true; // assume yes; first attempt surfaces errors

  _RecordState _recordState = _RecordState.idle;
  String _statusText = '';

  @override
  void initState() {
    super.initState();
    widget.controller.addListener(_onControllerChanged);
  }

  @override
  void dispose() {
    widget.controller.removeListener(_onControllerChanged);
    _sttSub?.cancel();
    _stt?.dispose();
    super.dispose();
  }

  void _onControllerChanged() {
    if (mounted) setState(() {});
  }

  Future<void> _startRecording() async {
    if (_recordState != _RecordState.idle) return;
    _live = '';
    final base = ref.read(gatewayBaseUrlProvider);
    _stt = RtSttClient(gatewayBaseUrl: base);
    _sttSub = _stt!.events.listen((ev) {
      if (!mounted) return;
      switch (ev.kind) {
        case SttEventKind.partial:
        case SttEventKind.finalResult:
          _live = ev.text;
          setState(() {
            _statusText = ev.text.isEmpty ? 'Listening…' : ev.text;
          });
          break;
        case SttEventKind.error:
          setState(() => _micReady = false);
          break;
        case SttEventKind.ready:
        case SttEventKind.closed:
          break;
      }
    });
    await _stt!.start();
    HapticFeedback.mediumImpact();
    if (mounted) {
      setState(() {
        _recordState = _RecordState.recording;
        _statusText = 'Listening…';
      });
    }
  }

  Future<void> _stopAndTranscribe() async {
    if (_recordState != _RecordState.recording) return;

    setState(() {
      _recordState = _RecordState.transcribing;
      _statusText = 'Transcribing…';
    });

    try {
      await _stt?.stop();
    } catch (_) {}
    await Future<void>.delayed(const Duration(milliseconds: 1800));
    if (!mounted) return;
    await _sttSub?.cancel();
    _sttSub = null;
    await _stt?.dispose();
    _stt = null;

    final text = _live.trim();
    if (text.isNotEmpty) {
      final existing = widget.controller.text.trim();
      final merged = existing.isEmpty ? text : '$existing $text';
      widget.controller.text = merged;
      widget.controller.selection = TextSelection.collapsed(
        offset: widget.controller.text.length,
      );
    }
    if (mounted) {
      setState(() {
        _recordState = _RecordState.idle;
        _statusText = '';
      });
    }
  }

  bool get _hasText => widget.controller.text.trim().isNotEmpty;

  @override
  Widget build(BuildContext context) {
    final busy = _recordState != _RecordState.idle;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Stack(
          children: [
            TextField(
              controller: widget.controller,
              autofocus: !busy,
              maxLines: 4,
              minLines: 2,
              onSubmitted: (_) => widget.onSubmit(),
              // Disable editing while recording/transcribing so the
              // soft keyboard doesn't pop up over the mic overlay.
              enabled: !busy,
              style: MezaTypography.memoryContent(
                size: 22,
                soft: MezaTypography.frauncesSoft,
                color: MezaColors.inkPrimary,
              ),
              decoration: InputDecoration(
                filled: true,
                fillColor: MezaColors.surfaceRaised,
                hintText: busy ? '' : 'Type or hold the mic',
                hintStyle: TextStyle(
                  color: MezaColors.inkSubtle.withValues(alpha: 0.65),
                ),
                border: OutlineInputBorder(
                  borderSide: BorderSide.none,
                  borderRadius: BorderRadius.circular(16),
                ),
                contentPadding: const EdgeInsets.fromLTRB(20, 20, 74, 20),
              ),
            ),
            // Status overlay: "Recording…" / "Transcribing…"
            if (_statusText.isNotEmpty)
              Positioned(
                left: 20,
                right: 74,
                top: 22,
                child: IgnorePointer(
                  child: Text(
                    _statusText,
                    style: MezaTypography.memoryContent(
                      size: 22,
                      soft: MezaTypography.frauncesSoft,
                      color: _recordState == _RecordState.recording
                          ? MezaColors.accentEmber
                          : MezaColors.inkMuted,
                    ),
                  ),
                ),
              ),
            Positioned(
              right: 14,
              top: 14,
              bottom: 14,
              child: _MicButton(
                state: _recordState,
                available: _micReady,
                onStart: _startRecording,
                onStop: _stopAndTranscribe,
              ),
            ),
          ],
        ),
        const SizedBox(height: 16),
        Row(
          children: [
            if (!_micReady)
              Expanded(
                child: Text(
                  'Tap the mic to enable voice input.',
                  style: MezaTypography.bodyLarge.copyWith(
                    color: MezaColors.inkMuted,
                    fontSize: 13,
                  ),
                ),
              )
            else
              const Spacer(),
            ElevatedButton(
              onPressed: !busy ? widget.onSubmit : null,
              style: ElevatedButton.styleFrom(
                backgroundColor: MezaColors.accentEmerald,
                foregroundColor: MezaColors.surfaceVoid,
                disabledBackgroundColor:
                    MezaColors.accentEmerald.withValues(alpha: 0.22),
              ),
              child: const Text("that's it"),
            ),
          ],
        ),
      ],
    );
  }
}

class _MicButton extends StatelessWidget {
  const _MicButton({
    required this.state,
    required this.available,
    required this.onStart,
    required this.onStop,
  });

  final _RecordState state;
  final bool available;
  final VoidCallback onStart;
  final VoidCallback onStop;

  @override
  Widget build(BuildContext context) {
    final recording = state == _RecordState.recording;
    final transcribing = state == _RecordState.transcribing;
    final enabled = available && state == _RecordState.idle;

    Color bgColor;
    if (!available) {
      bgColor = MezaColors.surfaceOverlay;
    } else if (recording) {
      bgColor = MezaColors.accentEmber;
    } else if (transcribing) {
      bgColor = MezaColors.accentEmber.withValues(alpha: 0.55);
    } else {
      bgColor = MezaColors.accentEmerald.withValues(alpha: 0.22);
    }

    return GestureDetector(
      onTapDown: enabled ? (_) => onStart() : null,
      onTapUp: recording ? (_) => onStop() : null,
      onTapCancel: recording ? () => onStop() : null,
      child: AnimatedContainer(
        duration: const Duration(milliseconds: 180),
        width: 48,
        height: 48,
        decoration: BoxDecoration(
          shape: BoxShape.circle,
          color: bgColor,
          boxShadow: recording
              ? [
                  BoxShadow(
                    color: MezaColors.accentEmber.withValues(alpha: 0.5),
                    blurRadius: 18,
                    spreadRadius: 3,
                  ),
                ]
              : null,
        ),
        child: transcribing
            ? const Padding(
                padding: EdgeInsets.all(12),
                child: CircularProgressIndicator(
                  strokeWidth: 2,
                  valueColor: AlwaysStoppedAnimation<Color>(Colors.white70),
                ),
              )
            : Icon(
                recording ? Icons.mic : Icons.mic_none,
                color: available
                    ? (recording
                        ? MezaColors.surfaceVoid
                        : MezaColors.accentEmerald)
                    : MezaColors.inkSubtle,
                size: 22,
              ),
      ),
    );
  }
}

class _ReflectPanel extends StatelessWidget {
  const _ReflectPanel({required this.captured});

  final String captured;

  @override
  Widget build(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          "i've got it.",
          style: MezaTypography.memoryContent(
            size: 24,
            soft: MezaTypography.frauncesSoft,
            color: MezaColors.accentEmber,
            weight: MezaTypography.weightRegular,
          ),
        ),
        const SizedBox(height: 16),
        Text(
          '"$captured"',
          style: MezaTypography.memoryContent(
            size: 20,
            soft: MezaTypography.frauncesVerySoft,
            color: MezaColors.inkMuted,
            weight: MezaTypography.weightLight,
          ),
        ),
      ],
    );
  }
}
