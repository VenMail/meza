import 'dart:async';

import 'package:flutter/material.dart';

import '../design/tokens.dart';

/// Contract for an audio recorder. Abstracted so widget tests can run
/// without a real microphone and so M1's `record`-package wiring drops
/// in without changing call sites.
abstract class VoiceRecorderController {
  Future<void> start();
  Future<String?> stop(); // returns recorded file path, null on failure
  Duration get elapsed;
  bool get isRecording;
}

/// No-op controller for tests. Emits a phantom elapsed time so the UI's
/// timer label renders. `stop` returns a fake path.
class MockVoiceRecorder implements VoiceRecorderController {
  MockVoiceRecorder();
  Duration _elapsed = Duration.zero;
  bool _recording = false;
  Timer? _ticker;

  @override
  Future<void> start() async {
    _recording = true;
    _elapsed = Duration.zero;
    _ticker = Timer.periodic(const Duration(milliseconds: 100), (_) {
      _elapsed += const Duration(milliseconds: 100);
    });
  }

  @override
  Future<String?> stop() async {
    _recording = false;
    _ticker?.cancel();
    return 'memory://mock/voice-note.m4a';
  }

  @override
  Duration get elapsed => _elapsed;

  @override
  bool get isRecording => _recording;
}

/// Voice-note recorder surface. Shows: a record-button orb that the
/// user holds (or taps to toggle), a live elapsed-time counter, and
/// two actions on stop — "use this" / "try again".
///
/// The widget intentionally has NO waveform visualization. Per the
/// voice-UX brief, the orb carries presence; a bouncing-bars waveform
/// would be ambient noise.
class VoiceNoteRecorder extends StatefulWidget {
  const VoiceNoteRecorder({
    super.key,
    required this.controller,
    required this.onCommit,
    required this.onCancel,
    this.maxDuration = const Duration(seconds: 60),
  });

  /// Recorder backend.
  final VoiceRecorderController controller;

  /// Called when the user commits the recording — parent posts it
  /// through the outreach or memory-capture pipeline.
  final ValueChanged<String> onCommit;

  /// Called when the user backs out.
  final VoidCallback onCancel;

  /// Soft cap — recorder auto-stops past this. 60s matches the v1
  /// outreach-template budget.
  final Duration maxDuration;

  @override
  State<VoiceNoteRecorder> createState() => _VoiceNoteRecorderState();
}

enum _Stage { prompt, recording, review }

class _VoiceNoteRecorderState extends State<VoiceNoteRecorder> {
  _Stage _stage = _Stage.prompt;
  Timer? _tickTimer;
  Timer? _maxTimer;
  Duration _elapsed = Duration.zero;
  String? _recordedPath;

  @override
  void dispose() {
    _tickTimer?.cancel();
    _maxTimer?.cancel();
    // Ensure the controller releases its own resources (mic handle,
    // periodic timer, etc.) if the user abandons the sheet mid-record.
    if (widget.controller.isRecording) {
      // Fire-and-forget: dispose must be synchronous.
      // ignore: discarded_futures
      widget.controller.stop();
    }
    super.dispose();
  }

  Future<void> _startRecording() async {
    await widget.controller.start();
    _tickTimer = Timer.periodic(const Duration(milliseconds: 100), (_) {
      if (!mounted) return;
      setState(() => _elapsed = widget.controller.elapsed);
    });
    _maxTimer = Timer(widget.maxDuration, () {
      if (mounted && _stage == _Stage.recording) _stopRecording();
    });
    setState(() => _stage = _Stage.recording);
  }

  Future<void> _stopRecording() async {
    _tickTimer?.cancel();
    _maxTimer?.cancel();
    final path = await widget.controller.stop();
    if (!mounted) return;
    setState(() {
      _recordedPath = path;
      _stage = _Stage.review;
    });
  }

  void _commit() {
    final p = _recordedPath;
    if (p == null) return;
    widget.onCommit(p);
  }

  void _retry() {
    setState(() {
      _recordedPath = null;
      _elapsed = Duration.zero;
      _stage = _Stage.prompt;
    });
  }

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.all(24),
      decoration: const BoxDecoration(
        color: MezaColors.surfaceRaised,
        borderRadius: BorderRadius.vertical(top: Radius.circular(20)),
      ),
      child: SafeArea(
        top: false,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            _Header(onCancel: widget.onCancel),
            const SizedBox(height: 20),
            switch (_stage) {
              _Stage.prompt => _PromptBody(onStart: _startRecording),
              _Stage.recording => _RecordingBody(
                  elapsed: _elapsed,
                  maxDuration: widget.maxDuration,
                  onStop: _stopRecording,
                ),
              _Stage.review => _ReviewBody(
                  elapsed: _elapsed,
                  onCommit: _commit,
                  onRetry: _retry,
                ),
            },
          ],
        ),
      ),
    );
  }
}

class _Header extends StatelessWidget {
  const _Header({required this.onCancel});
  final VoidCallback onCancel;
  @override
  Widget build(BuildContext context) {
    return Row(
      children: [
        Text(
          'voice note',
          style:
              MezaTypography.titleMedium.copyWith(color: MezaColors.inkPrimary),
        ),
        const Spacer(),
        IconButton(
          onPressed: onCancel,
          icon: const Icon(Icons.close, color: MezaColors.inkMuted),
          tooltip: 'cancel',
        ),
      ],
    );
  }
}

class _PromptBody extends StatelessWidget {
  const _PromptBody({required this.onStart});
  final VoidCallback onStart;
  @override
  Widget build(BuildContext context) {
    return Column(
      children: [
        Text(
          'hold the button to speak.\nor just tap it.',
          textAlign: TextAlign.center,
          style:
              MezaTypography.bodyMedium.copyWith(color: MezaColors.inkMuted),
        ),
        const SizedBox(height: 32),
        _RecordButton(
          active: false,
          onPressed: onStart,
          label: 'record',
        ),
        const SizedBox(height: 24),
      ],
    );
  }
}

class _RecordingBody extends StatelessWidget {
  const _RecordingBody({
    required this.elapsed,
    required this.maxDuration,
    required this.onStop,
  });
  final Duration elapsed;
  final Duration maxDuration;
  final VoidCallback onStop;
  @override
  Widget build(BuildContext context) {
    // Metric-free progress: just a warm ring. No "35s of 60s" counter.
    final pct = (elapsed.inMilliseconds / maxDuration.inMilliseconds).clamp(0.0, 1.0);
    return Column(
      children: [
        SizedBox(
          width: 120,
          height: 120,
          child: CircularProgressIndicator(
            value: pct,
            strokeWidth: 4,
            valueColor:
                const AlwaysStoppedAnimation<Color>(MezaColors.accentEmber),
            backgroundColor: MezaColors.surfaceOverlay,
          ),
        ),
        const SizedBox(height: 24),
        Text(
          'listening',
          style:
              MezaTypography.bodyMedium.copyWith(color: MezaColors.accentEmber),
        ),
        const SizedBox(height: 24),
        _RecordButton(
          active: true,
          onPressed: onStop,
          label: 'stop',
        ),
      ],
    );
  }
}

class _ReviewBody extends StatelessWidget {
  const _ReviewBody({
    required this.elapsed,
    required this.onCommit,
    required this.onRetry,
  });
  final Duration elapsed;
  final VoidCallback onCommit;
  final VoidCallback onRetry;

  @override
  Widget build(BuildContext context) {
    final _ = elapsed; // reserved for future display; we don't cite seconds
    return Column(
      children: [
        Text(
          'got it.',
          style: MezaTypography.memoryContent(
            size: 20,
            soft: MezaTypography.frauncesSoft,
            color: MezaColors.inkPrimary,
          ),
        ),
        const SizedBox(height: 16),
        Row(
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            TextButton(
              onPressed: onRetry,
              child: Text(
                'try again',
                style: MezaTypography.labelLarge
                    .copyWith(color: MezaColors.inkMuted),
              ),
            ),
            const SizedBox(width: 16),
            ElevatedButton(
              onPressed: onCommit,
              style: ElevatedButton.styleFrom(
                backgroundColor: MezaColors.accentEmerald,
                foregroundColor: MezaColors.surfaceVoid,
              ),
              child: const Text('use this'),
            ),
          ],
        ),
      ],
    );
  }
}

class _RecordButton extends StatelessWidget {
  const _RecordButton({
    required this.active,
    required this.onPressed,
    required this.label,
  });
  final bool active;
  final VoidCallback onPressed;
  final String label;

  @override
  Widget build(BuildContext context) {
    final color = active ? MezaColors.accentEmber : MezaColors.accentEmerald;
    return ElevatedButton(
      onPressed: onPressed,
      style: ElevatedButton.styleFrom(
        backgroundColor: color,
        foregroundColor: MezaColors.surfaceVoid,
        shape: const CircleBorder(),
        padding: const EdgeInsets.all(28),
      ),
      child: Text(
        label,
        style: MezaTypography.labelLarge.copyWith(
          color: MezaColors.surfaceVoid,
        ),
      ),
    );
  }
}
