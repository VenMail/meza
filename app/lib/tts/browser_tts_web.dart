// ignore_for_file: avoid_web_libraries_in_flutter, deprecated_member_use

import 'dart:async';
import 'dart:html' as html;

Future<bool> speakWithBrowserVoice(String text, {double volume = 1.0}) async {
  final trimmed = text.trim();
  if (trimmed.isEmpty) return false;

  final synth = html.window.speechSynthesis;
  final completer = Completer<bool>();
  final seconds = (trimmed.length / 12).ceil().clamp(2, 20).toInt();

  try {
    synth?.cancel();
    final utterance = html.SpeechSynthesisUtterance(trimmed)
      ..lang = 'en-US'
      ..rate = 0.98
      ..pitch = 1.0
      ..volume = volume.clamp(0.0, 1.0).toDouble();

    utterance.onEnd.listen((_) {
      if (!completer.isCompleted) completer.complete(true);
    });
    utterance.onError.listen((_) {
      if (!completer.isCompleted) completer.complete(false);
    });

    synth?.speak(utterance);
    return await completer.future.timeout(
      Duration(seconds: seconds),
      onTimeout: () => true,
    );
  } catch (_) {
    if (!completer.isCompleted) completer.complete(false);
    return false;
  }
}
