// Mezaam TTS layer — realtime relay edition.
//
// All speech goes through the gateway `/v1/tts/stream` WebSocket (see
// `core/gateway/src/tts_relay.rs`). The gateway picks Cartesia Sonic
// primary → Kokoro fallback. Cartesia emits phoneme timestamps so the
// mouth animates in real sync with the audio.
//
// Public surface: one class ([MezaTts]) and one Riverpod provider
// ([mezaTtsProvider]) so the whole app shares one client.

import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../api/providers.dart';
import '../companion/meza_speech.dart';
import 'rt_tts_client.dart';

enum TtsAvailability {
  unknown,
  available,
  unavailable,
}

class MezaTts {
  MezaTts._(this._client);

  final RtTtsClient _client;
  TtsAvailability _availability = TtsAvailability.available;

  TtsAvailability get availability => _availability;

  static Future<MezaTts> init({required String gatewayBaseUrl}) async {
    final client = RtTtsClient(gatewayBaseUrl: gatewayBaseUrl);
    return MezaTts._(client);
  }

  /// Speak [text] via the relay. If [driver] is provided, real phoneme-
  /// aligned visemes (Cartesia) or faked (Kokoro fallback) drive the
  /// mouth during playback.
  Future<void> speak(
    String text, {
    SpeechDriver? driver,
    bool faceTuckAtEnd = false,
  }) async {
    await _client.speak(
      text,
      driver: driver,
      faceTuckAtEnd: faceTuckAtEnd,
    );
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
  return MezaTts.init(gatewayBaseUrl: base);
});
