// Voice-pipeline latency instrumentation.
//
// Five milestones per voice turn:
//   micStart       — user tap / hold begins, mic acquired
//   firstPartial   — first interim transcript from STT
//   finalIntent    — classifier produced an intent from final transcript
//   ttsFirstAudio  — first PCM chunk arrived from TTS relay
//   ttsComplete    — playback finished (or user barged in)
//
// Reports p50/p95 deltas to Sentry breadcrumbs + a periodic summary
// print to the console so we can eyeball perf during dev.

import 'package:flutter/foundation.dart';
import 'package:sentry_flutter/sentry_flutter.dart';

class VoiceLatencyTracker {
  VoiceLatencyTracker._();
  static final VoiceLatencyTracker instance = VoiceLatencyTracker._();

  DateTime? _micStart;
  DateTime? _firstPartial;
  DateTime? _finalIntent;
  DateTime? _ttsFirstAudio;

  void micStart() {
    _micStart = DateTime.now();
    _firstPartial = null;
    _finalIntent = null;
    _ttsFirstAudio = null;
  }

  void firstPartial() {
    if (_firstPartial != null || _micStart == null) return;
    _firstPartial = DateTime.now();
    final ms = _firstPartial!.difference(_micStart!).inMilliseconds;
    _breadcrumb('voice.first_partial_ms', ms);
  }

  void finalIntent() {
    if (_finalIntent != null) return;
    _finalIntent = DateTime.now();
    final base = _micStart;
    if (base != null) {
      _breadcrumb(
        'voice.final_intent_ms',
        _finalIntent!.difference(base).inMilliseconds,
      );
    }
  }

  void ttsFirstAudio() {
    if (_ttsFirstAudio != null) return;
    _ttsFirstAudio = DateTime.now();
    final base = _finalIntent;
    if (base != null) {
      _breadcrumb(
        'voice.tts_ttfb_ms',
        _ttsFirstAudio!.difference(base).inMilliseconds,
      );
    }
  }

  void ttsComplete() {
    final base = _ttsFirstAudio;
    if (base == null) return;
    _breadcrumb(
      'voice.tts_duration_ms',
      DateTime.now().difference(base).inMilliseconds,
    );
  }

  void _breadcrumb(String name, int ms) {
    if (kDebugMode) {
      debugPrint('⏱ $name = ${ms}ms');
    }
    try {
      Sentry.addBreadcrumb(Breadcrumb(
        category: 'voice',
        message: name,
        data: {'ms': ms},
      ));
    } catch (_) {
      // Sentry may not be initialised in tests — silent.
    }
  }
}
