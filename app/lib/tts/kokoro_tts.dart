// Kokoro cloud TTS — OpenAI-compatible REST endpoint at api.kokorotts.com.
//
// Used as a fallback when the on-device TTS engine is unavailable (engine
// missing, no voice installed for the current locale, desktop build). Kokoro
// returns ~3-5× real-time MP3 audio which we stream via just_audio.
//
// Viseme animation uses fake grapheme-derived events (fakeVisemesFromText at
// 75 ms/char ≈ natural ~150 wpm) driven concurrently with audio playback.
//
// Voice is compile-time configurable:
//   --dart-define=KOKORO_VOICE=af_bella_umbrella  (default: af_bella)
//
// Concurrent [speak] calls: each call increments a generation counter;
// in-flight network requests and playback belonging to an older generation are
// abandoned as soon as the new one takes over. This matches the semantics of
// MezaTts — callers race through checkpoints quickly and only the latest
// utterance matters.

import 'dart:io';

import 'package:dio/dio.dart';
import 'package:flutter/foundation.dart';
import 'package:just_audio/just_audio.dart';
import 'package:path_provider/path_provider.dart';

import '../companion/meza_speech.dart';
import '../companion/meza_visemes.dart';

class KokoroTts {
  /// Voice ID. Override at compile time with --dart-define=KOKORO_VOICE=...
  static const _voice = String.fromEnvironment(
    'KOKORO_VOICE',
    defaultValue: 'af_bella',
  );

  static const _endpoint = 'https://api.kokorotts.com/v1/audio/speech';

  final _player = AudioPlayer();
  bool _disposed = false;

  /// Generation counter. Incremented on every [speak] and [stop] call so
  /// in-flight operations can detect that a newer call has superseded them.
  int _gen = 0;

  // ── Public API ────────────────────────────────────────────────────────────

  /// Speak [text] via Kokoro. Optionally drives viseme animation on [driver].
  ///
  /// If called while a previous [speak] is in progress, the previous one is
  /// abandoned (network request cancelled where possible, playback stopped).
  ///
  /// Never throws — returns silently on any failure.
  Future<void> speak(
    String text, {
    SpeechDriver? driver,
    bool faceTuckAtEnd = false,
  }) async {
    if (_disposed || text.trim().isEmpty) return;

    // Cancel any in-progress utterance and take the generation slot.
    _gen++;
    final myGen = _gen;
    try { await _player.stop(); } catch (_) {}

    File? tmpFile;
    try {
      final dio = Dio(
        BaseOptions(connectTimeout: const Duration(seconds: 10)),
      );
      final resp = await dio.post<List<int>>(
        _endpoint,
        data: {
          'model': 'kokoro',
          'input': text,
          'voice': _voice,
          'response_format': 'mp3',
        },
        options: Options(
          responseType: ResponseType.bytes,
          receiveTimeout: const Duration(seconds: 30),
        ),
      );

      // Stale check: a newer speak/stop took over while we were fetching.
      if (myGen != _gen || _disposed) return;

      if (resp.statusCode != 200 || resp.data == null) {
        debugPrint('kokoro_tts: server returned ${resp.statusCode}');
        return;
      }

      final dir = await getTemporaryDirectory();
      tmpFile = File('${dir.path}/kokoro_$myGen.mp3');
      await tmpFile.writeAsBytes(resp.data!);

      if (myGen != _gen || _disposed) return;

      // Drive fake visemes and play audio concurrently. The viseme timing
      // (75 ms/char ≈ 150 wpm) tracks natural speech closely enough that
      // the mouth reads as alive even if the exact sync drifts slightly.
      Future<void> playAudio() async {
        await _player.setAudioSource(AudioSource.uri(Uri.file(tmpFile!.path)));
        if (myGen != _gen || _disposed) return;
        await _player.play();
      }

      final futures = <Future<void>>[
        playAudio(),
        if (driver != null)
          driver.speak(
            fakeVisemesFromText(text),
            faceTuckAtEnd: faceTuckAtEnd,
          ),
      ];
      await Future.wait(futures);
    } catch (e) {
      debugPrint('kokoro_tts: $e');
    } finally {
      tmpFile?.delete().ignore();
    }
  }

  /// Stop playback immediately. Does NOT cancel a concurrent [speak] network
  /// request that is still in flight — it will be abandoned when it resolves
  /// and finds the generation has changed.
  Future<void> stop() async {
    _gen++;
    try { await _player.stop(); } catch (_) {}
  }

  /// Release resources. After [dispose] any pending [speak] calls complete
  /// silently without producing audio.
  Future<void> dispose() async {
    _disposed = true;
    _gen++;
    try { await _player.stop(); } catch (_) {}
    await _player.dispose();
  }
}
