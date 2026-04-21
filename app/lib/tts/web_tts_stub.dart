// Non-web stub for WebTtsService.
// On mobile/desktop, TTS is handled by MezaTts (flutter_tts + Kokoro cloud).
// This file is imported when dart.library.html is NOT available.

/// No-op TTS service for non-web platforms.
class WebTtsService {
  Future<void> speak(String text, {String voice = 'af_heart'}) async {}
  void stop() {}
}

/// Always false on non-web platforms.
Future<bool> isKokoroAvailable() async => false;
