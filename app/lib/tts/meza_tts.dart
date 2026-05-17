// Mezaam TTS layer — realtime relay edition.
//
// All speech goes through the gateway `/v1/tts/stream` WebSocket (see
// `core/gateway/src/tts_relay.rs`). The gateway picks Cartesia Sonic
// primary → Kokoro fallback. Cartesia emits phoneme timestamps so the
// mouth animates in real sync with the audio.
//
// Public surface: one class ([MezaTts]) and one Riverpod provider
// ([mezaTtsProvider]) so the whole app shares one client.

import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../api/providers.dart';
import '../companion/meza_speech.dart';
import 'browser_tts_stub.dart' if (dart.library.html) 'browser_tts_web.dart';
import 'rt_tts_client.dart';

enum TtsAvailability {
  unknown,
  available,
  unavailable,
}

class MezaTts {
  MezaTts._(this._client, this.volume);

  final RtTtsClient _client;
  final double volume;
  final TtsAvailability _availability = TtsAvailability.available;

  TtsAvailability get availability => _availability;

  static Future<MezaTts> init({
    required String gatewayBaseUrl,
    required String voice,
    required double volume,
  }) async {
    final client = RtTtsClient(
      gatewayBaseUrl: gatewayBaseUrl,
      voice: voice,
      volume: volume,
    );
    return MezaTts._(client, volume);
  }

  /// Speak [text] via the relay. If [driver] is provided, real phoneme-
  /// aligned visemes (Cartesia) or faked (Kokoro fallback) drive the
  /// mouth during playback.
  Future<void> speak(
    String text, {
    SpeechDriver? driver,
    bool faceTuckAtEnd = false,
    String? voice,
    VoidCallback? onPlaybackStart,
  }) async {
    final relay = _client.speak(
      text,
      driver: driver,
      faceTuckAtEnd: faceTuckAtEnd,
      voice: voice,
      onPlaybackStart: onPlaybackStart,
    );
    final played = kIsWeb
        ? await relay.timeout(
            const Duration(seconds: 12),
            onTimeout: () {
              unawaited(_client.stop());
              return false;
            },
          )
        : await relay;
    if (played) return;

    Future<void>? mouth;
    onPlaybackStart?.call();
    if (driver != null) {
      mouth = driver.speakText(text, faceTuckAtEnd: faceTuckAtEnd);
    }
    final spoke = await speakWithBrowserVoice(text, volume: volume);
    if (!spoke) {
      driver?.cancel();
    }
    await mouth;
  }

  Future<void> stop() async {
    await _client.stop();
  }

  Future<void> dispose() async {
    await _client.dispose();
  }
}

// ── Riverpod wiring ────────────────────────────────────────────────

final mezaTtsProvider = FutureProvider<MezaTts>((ref) {
  final base = ref.watch(gatewayBaseUrlProvider);
  final voice = ref.watch(mezaTtsVoiceProvider);
  final volume = ref.watch(mezaTtsVolumeProvider);
  final ttsFuture = MezaTts.init(
    gatewayBaseUrl: base,
    voice: voice,
    volume: volume,
  );
  ref.onDispose(() {
    unawaited(ttsFuture.then((tts) => tts.dispose()));
  });
  return ttsFuture;
});

final mezaTtsVoiceProvider = Provider<String>((ref) => 'warmer');

final mezaTtsVolumeProvider =
    StateNotifierProvider<MezaTtsVolumeController, double>(
  (ref) => MezaTtsVolumeController(),
);

class MezaTtsVolumeController extends StateNotifier<double> {
  MezaTtsVolumeController() : super(1.0) {
    unawaited(_load());
  }

  static const _key = 'meza.tts.volume';

  Future<void> _load() async {
    final prefs = await SharedPreferences.getInstance();
    final saved = prefs.getDouble(_key);
    if (saved != null) {
      state = saved.clamp(0.0, 1.0).toDouble();
    }
  }

  Future<void> setVolume(double value) async {
    final next = value.clamp(0.0, 1.0).toDouble();
    state = next;
    final prefs = await SharedPreferences.getInstance();
    await prefs.setDouble(_key, next);
  }
}
