// Voice-Activity Detector.
//
// Polls microphone amplitude via the `record` package at ~12 Hz and fires
// callbacks when speech starts and ends. Designed to run ON TOP of an active
// recording session — [Record.getAmplitude] works while [Record.start] is
// already capturing, so a single [Record] instance serves both purposes.
//
// Tuning guide:
//   _voiceThreshold   — dBFS above which a sample counts as speech.
//                        -35 is a good starting point; raise if you're in a
//                        noisy environment, lower if the mic is far away.
//   _silenceHoldMs    — how long consecutive quiet samples must last before
//                        onSpeechEnd fires. 700ms prevents false-ends mid-
//                        sentence (natural pauses are ~300-500ms).
//   _minSpeechMs      — blips shorter than this are ignored (finger taps,
//                        plosive pops before the user actually speaks).
//   _pollIntervalMs   — 80ms (12 Hz) is cheap and more than sufficient for
//                        human speech onset detection.

import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:record/record.dart';

class VadDetector {
  static const _voiceThreshold = -30.0;   // dBFS; above = voice
  static const _pollIntervalMs = 80;       // 12 Hz
  static const _silenceHoldMs  = 700;      // ms quiet before speechEnd fires
  static const _minSpeechMs    = 200;      // ignore blips shorter than this

  /// The actively-recording [Record] instance to poll for amplitude.
  final Record recorder;

  /// Called once when voice energy is first detected after silence.
  final VoidCallback? onSpeechStart;

  /// Called when [_silenceHoldMs] of quiet follows a speech segment.
  /// [utteranceDuration] is the total time from speech onset to silence.
  final void Function(Duration utteranceDuration)? onSpeechEnd;

  /// Called on every poll tick with the current dBFS level (negative float).
  /// Useful for driving amplitude visualisations.
  final void Function(double dBFS)? onAmplitude;

  Timer?   _timer;
  bool     _isSpeaking  = false;
  DateTime? _speechStart;
  DateTime? _lastVoice;

  VadDetector({
    required this.recorder,
    this.onSpeechStart,
    this.onSpeechEnd,
    this.onAmplitude,
  });

  // ── Lifecycle ─────────────────────────────────────────────────────────────

  /// Start polling. Idempotent.
  void start() {
    _timer?.cancel();
    _isSpeaking  = false;
    _speechStart = null;
    _lastVoice   = null;

    _timer = Timer.periodic(
      const Duration(milliseconds: _pollIntervalMs),
      _poll,
    );
  }

  /// Stop polling. If speech was in progress an [onSpeechEnd] event is fired.
  void stop() {
    _timer?.cancel();
    _timer = null;

    if (_isSpeaking && _speechStart != null) {
      final dur = DateTime.now().difference(_speechStart!);
      if (dur.inMilliseconds > _minSpeechMs) {
        onSpeechEnd?.call(dur);
      }
    }
    _isSpeaking  = false;
    _speechStart = null;
    _lastVoice   = null;
  }

  void dispose() {
    _timer?.cancel();
    _timer = null;
  }

  // ── Internal ──────────────────────────────────────────────────────────────

  Future<void> _poll(Timer _) async {
    try {
      final amp  = await recorder.getAmplitude();
      final dBFS = amp.current;
      onAmplitude?.call(dBFS);

      final now     = DateTime.now();
      final isVoice = dBFS > _voiceThreshold;

      if (isVoice) {
        _lastVoice = now;
        if (!_isSpeaking) {
          _isSpeaking  = true;
          _speechStart = now;
          onSpeechStart?.call();
        }
      } else if (_isSpeaking) {
        final silenceDur = _lastVoice == null
            ? _silenceHoldMs + 1
            : now.difference(_lastVoice!).inMilliseconds;

        if (silenceDur > _silenceHoldMs) {
          final speechDur = now.difference(_speechStart ?? now);
          _isSpeaking  = false;
          _speechStart = null;
          _lastVoice   = null;

          if (speechDur.inMilliseconds > _minSpeechMs) {
            onSpeechEnd?.call(speechDur);
          }
        }
      }
    } catch (e) {
      debugPrint('vad: poll error $e');
    }
  }
}
