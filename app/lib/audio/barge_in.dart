// Barge-in detector — fires onBargeIn() when the user's voice is loud
// enough for long enough while Meza is speaking. Used by the companion
// view to halt TTS and open the mic mid-sentence.
//
// Runs its own lightweight mic stream via `record: ^5.x`. Computes dBFS
// locally from s16le PCM chunks (same math as rt_stt_client). Threshold:
// dBFS > -35 for ≥150ms continuous → barge-in.
//
// Web: record v5 supports `startStream` via WebAudio under the hood,
// but the echo-cancellation story is weaker there — keep the same
// threshold, accept that noisy rooms may occasionally false-fire.

import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:record/record.dart';

class BargeInDetector {
  BargeInDetector({
    this.dbfsThreshold = -35.0,
    this.sustainedMs = 150,
  });

  final double dbfsThreshold;
  final int sustainedMs;

  final _recorder = AudioRecorder();
  StreamSubscription<List<int>>? _sub;
  Stopwatch? _hotSince;
  VoidCallback? _onBargeIn;
  bool _running = false;

  bool get isRunning => _running;

  /// Start listening. [onBargeIn] fires at most once per start() call;
  /// the detector auto-stops after firing so the caller can start its
  /// own STT session without fighting over the mic.
  Future<void> start(VoidCallback onBargeIn) async {
    if (_running) return;
    _running = true;
    _onBargeIn = onBargeIn;
    _hotSince = null;
    try {
      if (!await _recorder.hasPermission()) {
        _running = false;
        return;
      }
      final stream = await _recorder.startStream(const RecordConfig(
        encoder: AudioEncoder.pcm16bits,
        sampleRate: 16000,
        numChannels: 1,
      ));
      _sub = stream.listen(_onChunk, onError: (Object e) {
        debugPrint('barge_in: stream error $e');
      });
    } catch (e) {
      debugPrint('barge_in: start failed $e');
      _running = false;
    }
  }

  Future<void> stop() async {
    if (!_running) return;
    _running = false;
    _onBargeIn = null;
    _hotSince = null;
    await _sub?.cancel();
    _sub = null;
    try {
      await _recorder.stop();
    } catch (_) {}
  }

  Future<void> dispose() async {
    await stop();
    try {
      await _recorder.dispose();
    } catch (_) {}
  }

  void _onChunk(List<int> bytes) {
    if (!_running || bytes.length < 2) return;
    final db = _dbfs(bytes);
    if (db > dbfsThreshold) {
      _hotSince ??= Stopwatch()..start();
      if (_hotSince!.elapsedMilliseconds >= sustainedMs) {
        final cb = _onBargeIn;
        _onBargeIn = null;
        // Auto-stop: caller will open their own mic session.
        unawaited(stop());
        if (cb != null) cb();
      }
    } else {
      _hotSince = null;
    }
  }

  static double _dbfs(List<int> s16le) {
    final n = s16le.length >> 1;
    if (n == 0) return -120.0;
    var sumSq = 0.0;
    for (var i = 0; i + 1 < s16le.length; i += 2) {
      final lo = s16le[i];
      final hi = s16le[i + 1];
      var v = (hi << 8) | lo;
      if (v & 0x8000 != 0) v -= 0x10000;
      final f = v / 32768.0;
      sumSq += f * f;
    }
    final rms = math.sqrt(sumSq / n);
    if (rms <= 0) return -120.0;
    return 20 * math.log(rms) / math.ln10;
  }
}
