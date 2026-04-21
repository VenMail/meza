// Web TTS via Kokoro FastAPI (OpenAI-compatible endpoint).
//
// Calls https://api.brainpad.me/v1/tts/v1/audio/speech (configured via
// MEZAAM_GATEWAY_URL dart-define), receives raw WAV bytes, and plays them
// via an HTML5 <audio> element.
//
// Only compiled on web (`dart.library.html`). The mobile path uses the
// existing native TTS service (flutter_tts + KokoroTts fallback).
//
// ── Autoplay policy ───────────────────────────────────────────────────────
// Browsers block HTMLMediaElement.play() unless triggered by a user gesture.
// The returned Promise/Future REJECTS IMMEDIATELY (DOMException) when
// blocked — it does NOT hang. The old code used `.catchError((_) {})` which
// caught the rejection but then left `await completer.future` hanging
// forever (onEnded never fires if play never started). Fixed by catching
// the rejection and returning early instead.
//
// After any user interaction (tap, click, key) "sticky user activation" is
// granted for the session — all subsequent play() calls work regardless of
// async depth. So triggering speak() inside a postFrameCallback is fine
// once the user has tapped anything on the page.

// ignore: avoid_web_libraries_in_flutter
import 'dart:async';
// ignore: avoid_web_libraries_in_flutter
import 'dart:convert';
// ignore: avoid_web_libraries_in_flutter
import 'dart:html' as html;
// ignore: avoid_web_libraries_in_flutter
import 'dart:js' as js;
import 'dart:typed_data';

import 'package:flutter/foundation.dart';

// Same domain as the REST gateway → no CORS issues.
// Kokoro FastAPI proxied at /v1/tts/ by nginx on the server.
const _kTtsEndpoint =
    '${String.fromEnvironment('MEZAAM_GATEWAY_URL', defaultValue: 'https://api.brainpad.me')}'
    '/v1/tts/v1/audio/speech';

/// Web-only TTS service backed by Kokoro FastAPI.
class WebTtsService {
  html.AudioElement? _current;
  // Completer for the currently-playing audio. Resolved by stop() so any
  // code awaiting speak() wakes up immediately when interrupted.
  Completer<void>? _playCompleter;

  /// Speak [text]. Returns when playback finishes.
  ///
  /// Returns immediately (silent) when:
  ///  - text is empty
  ///  - the network request fails / times out
  ///  - the browser blocks autoplay (no prior user gesture on this page)
  ///
  /// Never throws.
  Future<void> speak(String text, {String voice = 'af_heart'}) async {
    if (text.isEmpty) return;
    // Cancel any currently-playing audio and resolve its waiter.
    stop();

    try {
      final bytes = await _fetchAudio(text, voice);
      if (bytes == null || bytes.isEmpty) return;

      final blob = html.Blob([bytes], 'audio/wav');
      final url = html.Url.createObjectUrlFromBlob(blob);
      final audio = html.AudioElement(url);
      _current = audio;

      final completer = Completer<void>();
      _playCompleter = completer;

      audio.onEnded.listen((_) {
        html.Url.revokeObjectUrl(url);
        if (!completer.isCompleted) completer.complete();
      });
      audio.onError.listen((_) {
        html.Url.revokeObjectUrl(url);
        if (!completer.isCompleted) completer.complete();
      });

      // CRITICAL: play() rejects IMMEDIATELY when autoplay is blocked.
      // We MUST use try/catch — NOT .catchError() — so we can detect the
      // rejection and return early. .catchError() would swallow it and
      // leave completer.future hanging forever (onEnded never fires if
      // play never started).
      try {
        await audio.play();
      } catch (e) {
        // Autoplay blocked — no user gesture context yet.
        debugPrint('web_tts: autoplay blocked (needs user gesture first)');
        html.Url.revokeObjectUrl(url);
        _current = null;
        _playCompleter = null;
        return;
      }
      // Audio is actually playing — wait up to 90s for completion.
      await completer.future.timeout(
        const Duration(seconds: 90),
        onTimeout: () {},
      );
    } catch (e) {
      debugPrint('web_tts: speak error: $e');
    } finally {
      _current = null;
      _playCompleter = null;
    }
  }

  /// Fetch WAV bytes from the Kokoro endpoint via XHR.
  ///
  /// Using dart:html XHR directly (instead of Dio) for reliable
  /// arraybuffer binary responses on Flutter web.
  Future<Uint8List?> _fetchAudio(String text, String voice) async {
    final completer = Completer<Uint8List?>();

    final xhr = html.HttpRequest()
      ..open('POST', _kTtsEndpoint)
      ..setRequestHeader('Content-Type', 'application/json')
      ..responseType = 'arraybuffer'
      ..timeout = 15000; // 15s

    xhr.onLoad.listen((_) {
      if (!completer.isCompleted) {
        if (xhr.status == 200) {
          final buf = xhr.response as ByteBuffer?;
          if (buf != null && buf.lengthInBytes > 0) {
            completer.complete(Uint8List.view(buf));
          } else {
            debugPrint('web_tts: empty audio response (status 200)');
            completer.complete(null);
          }
        } else {
          debugPrint('web_tts: HTTP ${xhr.status}');
          completer.complete(null);
        }
      }
    });
    xhr.onError.listen((_) {
      if (!completer.isCompleted) {
        debugPrint('web_tts: XHR network error');
        completer.complete(null);
      }
    });
    xhr.onTimeout.listen((_) {
      if (!completer.isCompleted) {
        debugPrint('web_tts: XHR timeout');
        completer.complete(null);
      }
    });

    try {
      xhr.send(jsonEncode({
        'model': 'kokoro',
        'input': text,
        'voice': voice,
        'response_format': 'wav',
        'speed': 1.0,
      }));
    } catch (e) {
      debugPrint('web_tts: XHR send error: $e');
      return null;
    }

    return completer.future;
  }

  /// Stop current playback immediately. Also resolves any pending speak()
  /// future so callers are not left awaiting a silent continuation.
  void stop() {
    _current?.pause();
    _current = null;
    final c = _playCompleter;
    _playCompleter = null;
    if (c != null && !c.isCompleted) c.complete();
  }
}

/// Check if the Kokoro TTS endpoint is reachable (non-blocking ping).
Future<bool> isKokoroAvailable() async {
  final completer = Completer<bool>();
  final xhr = html.HttpRequest()
    ..open('HEAD', _kTtsEndpoint)
    ..timeout = 3000;
  xhr.onLoad.listen((_) {
    if (!completer.isCompleted) completer.complete(xhr.status != 0);
  });
  xhr.onError.listen((_) {
    if (!completer.isCompleted) completer.complete(false);
  });
  xhr.onTimeout.listen((_) {
    if (!completer.isCompleted) completer.complete(false);
  });
  try {
    xhr.send();
  } catch (_) {
    return false;
  }
  return completer.future;
}

/// Stub-compatible — keeps dart:js import live on web builds.
// ignore: unused_element
void _unused() => js.context;
