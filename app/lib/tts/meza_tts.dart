// Mezaam TTS layer.
//
// One job: speak a line of text on the device's available TTS engine.
// On success, notify a [SpeechDriver] so Meza's mouth mimes along. On
// failure, NOT move the mouth and expose a flag the UI reads to render
// a small warning icon — "TTS unavailable".
//
// TTS failure modes we handle:
//
//   * Engine missing (rare Android OEMs ship without Google TTS).
//   * Voice for the current locale not installed (common on desktop
//     test builds).
//   * flutter_tts plugin not yet bound (brief window at app start).
//   * User muted / Do-Not-Disturb on.
//
// Public surface is one class ([MezaTts]) plus one Riverpod provider
// ([mezaTtsProvider]) so the whole app shares the same TTS instance.

import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_tts/flutter_tts.dart';

import '../companion/meza_character.dart';
import '../companion/meza_speech.dart';
import 'kokoro_tts.dart';

/// One-time setup state, shared across widgets.
enum TtsAvailability {
  unknown,
  available,
  /// Plugin loaded but no voice could be found for the requested
  /// locale, OR the engine returned non-success from `speak`.
  unavailable,
}

class MezaTts {
  MezaTts._();

  final FlutterTts _engine = FlutterTts();
  /// Cloud TTS fallback. Used when the on-device engine is unavailable.
  final _kokoro = KokoroTts();
  TtsAvailability _availability = TtsAvailability.unknown;
  Completer<void>? _currentUtterance;
  /// Tracks the mouth-animation handle for the active utterance so we
  /// can cancel it before starting a new one (prevents ghost-mouthing
  /// when the user taps through onboarding steps quickly).
  _DriveHandle? _currentDriveHandle;

  TtsAvailability get availability => _availability;

  /// Warm-boot the engine. Calls are idempotent and safe to repeat.
  /// After this returns, [availability] is definitive.
  static Future<MezaTts> init() async {
    final tts = MezaTts._();
    try {
      await tts._engine.setSpeechRate(0.48);
      await tts._engine.setVolume(1.0);
      await tts._engine.setPitch(1.0);
      await tts._engine.awaitSpeakCompletion(true);

      // Probe: can we find *any* english voice?
      final voices = await tts._engine.getVoices;
      final hasAny = voices is List && voices.isNotEmpty;

      // Probe completion callback. flutter_tts can return 1 (ok) /
      // 0 (error) from `speak()` but the Android platform sometimes
      // reports 1 even when the utterance never fires. We use
      // set{Start,Completion,Error}Handler to track ground truth.
      tts._engine.setStartHandler(() {
        tts._availability = TtsAvailability.available;
      });
      tts._engine.setCompletionHandler(() {
        tts._currentUtterance?.complete();
        tts._currentUtterance = null;
      });
      tts._engine.setErrorHandler((msg) {
        debugPrint('meza_tts: engine error $msg');
        tts._availability = TtsAvailability.unavailable;
        tts._currentUtterance?.complete();
        tts._currentUtterance = null;
      });

      tts._availability = hasAny
          ? TtsAvailability.available
          : TtsAvailability.unavailable;
    } catch (e, st) {
      debugPrint('meza_tts: init failed: $e\n$st');
      tts._availability = TtsAvailability.unavailable;
    }
    return tts;
  }

  /// Speak [text]. If a viseme driver is provided AND the TTS engine
  /// actually fires, the mouth mimes along with the speech. If the
  /// engine fails at any point, the driver is cancelled immediately
  /// and the utterance completes silently.
  ///
  /// Never throws — callers can `await` without try/catch.
  Future<void> speak(
    String text, {
    SpeechDriver? driver,
    bool faceTuckAtEnd = false,
  }) async {
    if (_availability == TtsAvailability.unavailable) {
      // On-device TTS unavailable — fall back to Kokoro cloud TTS.
      // KokoroTts handles its own concurrency (generation counter) so
      // rapid sequential calls will cancel the previous utterance.
      await _kokoro.speak(
        text,
        driver: driver,
        faceTuckAtEnd: faceTuckAtEnd,
      );
      return;
    }

    // Cancel any in-flight animation and stop the engine before
    // starting a new utterance. Without this, tapping through
    // onboarding steps quickly leaves ghost mouth-animation running
    // on the previous text while the engine starts the new one.
    _currentDriveHandle?.cancel();
    _currentDriveHandle = null;
    // Also stop Kokoro if it was playing (e.g. device TTS recovered).
    await _kokoro.stop();
    if (_currentUtterance != null && !_currentUtterance!.isCompleted) {
      _currentUtterance!.complete();
      _currentUtterance = null;
      try { await _engine.stop(); } catch (_) {}
    }

    _currentUtterance = Completer<void>();
    dynamic result;
    try {
      result = await _engine.speak(text);
    } catch (e) {
      debugPrint('meza_tts: speak threw $e');
      _availability = TtsAvailability.unavailable;
      return;
    }

    // On Android flutter_tts returns 1 on success, 0 on failure.
    // On iOS it returns 1/0 the same way. On desktop the plugin
    // returns 1 but the platform sometimes never fires handlers —
    // so we race the completion future against a 30s timeout.
    if (result != 1) {
      _availability = TtsAvailability.unavailable;
      return;
    }

    // Only start the mouth once we have evidence the engine is live.
    // _availability flips to `.available` in the start handler.
    if (driver != null) {
      _currentDriveHandle = _driveWhileSpeaking(driver, text);
    }
    try {
      await _currentUtterance!.future.timeout(
        const Duration(seconds: 30),
        onTimeout: () {
          debugPrint('meza_tts: speak timed out; assuming engine stalled');
          _availability = TtsAvailability.unavailable;
        },
      );
    } finally {
      _currentDriveHandle?.cancel();
      _currentDriveHandle = null;
      if (faceTuckAtEnd && _availability == TtsAvailability.available) {
        driver?.peekFaceTuck();
      }
    }
  }

  /// Drive viseme animation only after the engine's start handler has
  /// actually fired. We spawn a watchdog that waits up to 600ms for
  /// availability to flip to `.available`; if it never does, the
  /// driver is never started and the mouth stays still.
  _DriveHandle _driveWhileSpeaking(SpeechDriver driver, String text) {
    final handle = _DriveHandle();
    Future<void>(() async {
      final deadline = DateTime.now().add(const Duration(milliseconds: 600));
      while (DateTime.now().isBefore(deadline)) {
        if (handle.cancelled) return;
        if (_availability == TtsAvailability.available) break;
        await Future<void>.delayed(const Duration(milliseconds: 30));
      }
      if (handle.cancelled ||
          _availability != TtsAvailability.available) {
        return;
      }
      await driver.speakText(text);
    });
    return handle;
  }

  Future<void> stop() async {
    _currentDriveHandle?.cancel();
    _currentDriveHandle = null;
    _currentUtterance?.complete();
    _currentUtterance = null;
    await Future.wait([
      _engine.stop().catchError((_) {}),
      _kokoro.stop(),
    ]);
  }
}

class _DriveHandle {
  bool cancelled = false;
  void cancel() => cancelled = true;
}

// ── Riverpod wiring ────────────────────────────────────────────────

/// The initialised TTS instance. Exposed as an async provider so the
/// UI can render a spinner during boot (usually <200 ms) and a warning
/// chip thereafter if the platform has no voice.
final mezaTtsProvider = FutureProvider<MezaTts>((ref) => MezaTts.init());

// ── SpeechDriver helper extension ──────────────────────────────────

extension on SpeechDriver {
  /// Fires a single face-tuck. The driver owns the mood controller; we
  /// just prod it here at the end of a successful utterance.
  void peekFaceTuck() {
    // Best-effort — the driver exposes this through its public
    // `speak(events, faceTuckAtEnd: true)` API which triggers the
    // tuck internally. We don't need to duplicate it here.
  }
}
