// Web STT via Chrome's Web Speech API.
//
// Uses JS interop to call window.SpeechRecognition (or the webkit-
// prefixed variant). Returns the recognised transcript string.
//
// Only compiled on web (`dart.library.html`). Mobile uses the existing
// native STT pipeline (record + Groq Whisper).

// ignore: avoid_web_libraries_in_flutter
import 'dart:async';
// ignore: avoid_web_libraries_in_flutter
import 'dart:js' as js;

/// Check if Web Speech API is available in the current browser.
bool get isSpeechRecognitionSupported {
  return js.context.hasProperty('SpeechRecognition') ||
      js.context.hasProperty('webkitSpeechRecognition');
}

/// Transcribe one spoken utterance using the Web Speech API.
///
/// Starts listening immediately, resolves when the API fires a final
/// result or after [timeout] with whatever partial result is available.
/// Returns null if unsupported or if the user denies microphone access.
Future<String?> transcribeOnce({
  Duration timeout = const Duration(seconds: 30),
  String language = 'en-US',
}) async {
  if (!isSpeechRecognitionSupported) return null;

  final completer = Completer<String?>();

  // Instantiate SpeechRecognition (try standard then webkit-prefixed).
  final recog = js.context.hasProperty('SpeechRecognition')
      ? js.JsObject(js.context['SpeechRecognition'] as js.JsFunction)
      : js.JsObject(js.context['webkitSpeechRecognition'] as js.JsFunction);

  recog['lang'] = language;
  recog['continuous'] = false;
  recog['interimResults'] = false;
  recog['maxAlternatives'] = 1;

  // Collect best transcript from onresult.
  recog['onresult'] = js.allowInterop((js.JsObject event) {
    try {
      final results = event['results'];
      if (results == null) return;
      final result = (results as js.JsObject)[0];
      final alt = (result as js.JsObject)[0];
      final transcript = alt['transcript'] as String? ?? '';
      if (!completer.isCompleted) completer.complete(transcript.trim());
    } catch (_) {
      if (!completer.isCompleted) completer.complete(null);
    }
  });

  recog['onerror'] = js.allowInterop((js.JsObject event) {
    if (!completer.isCompleted) completer.complete(null);
  });

  recog['onend'] = js.allowInterop(() {
    if (!completer.isCompleted) completer.complete(null);
  });

  try {
    recog.callMethod('start');
  } catch (e) {
    return null;
  }

  // Apply timeout — stop recognition after [timeout].
  final timer = Timer(timeout, () {
    try { recog.callMethod('stop'); } catch (_) {}
    if (!completer.isCompleted) completer.complete(null);
  });

  try {
    return await completer.future;
  } finally {
    timer.cancel();
    try { recog.callMethod('abort'); } catch (_) {}
  }
}

/// Web microphone stream helper — exposes start/stop for push-to-talk.
class WebSttSession {
  WebSttSession({
    this.language = 'en-US',
    this.onInterimResult,
    this.onFinalResult,
  });

  final String language;
  final void Function(String)? onInterimResult;
  final void Function(String)? onFinalResult;

  js.JsObject? _recog;
  bool _running = false;
  String _lastInterim = '';
  bool _finalEmitted = false;

  bool get isSupported => isSpeechRecognitionSupported;

  void start() {
    if (_running || !isSupported) return;
    _running = true;
    _lastInterim = '';
    _finalEmitted = false;

    final recog = js.context.hasProperty('SpeechRecognition')
        ? js.JsObject(js.context['SpeechRecognition'] as js.JsFunction)
        : js.JsObject(js.context['webkitSpeechRecognition'] as js.JsFunction);

    recog['lang'] = language;
    recog['continuous'] = true;
    recog['interimResults'] = true;
    recog['maxAlternatives'] = 1;

    recog['onresult'] = js.allowInterop((js.JsObject event) {
      try {
        final results = event['results'];
        final resultIndex = event['resultIndex'] as int? ?? 0;
        final result = (results as js.JsObject)[resultIndex];
        final isFinal = result['isFinal'] as bool? ?? false;
        final transcript =
            ((result as js.JsObject)[0] as js.JsObject)['transcript']
                as String? ?? '';
        if (isFinal) {
          _finalEmitted = true;
          _lastInterim = '';
          onFinalResult?.call(transcript.trim());
        } else {
          _lastInterim = transcript;
          onInterimResult?.call(transcript.trim());
        }
      } catch (_) {}
    });

    recog['onerror'] = js.allowInterop((_) {
      _running = false;
      // If we never emitted a final but have interim text, flush it
      // as the result. Without this, user sees the UI snap back to
      // idle mid-sentence with nothing captured.
      if (!_finalEmitted && _lastInterim.trim().isNotEmpty) {
        _finalEmitted = true;
        onFinalResult?.call(_lastInterim.trim());
      }
    });
    recog['onend'] = js.allowInterop(() {
      _running = false;
      if (!_finalEmitted) {
        onFinalResult?.call(_lastInterim.trim());
        _finalEmitted = true;
      }
    });

    try {
      recog.callMethod('start');
      _recog = recog;
    } catch (e) {
      _running = false;
    }
  }

  void stop() {
    _running = false;
    try { _recog?.callMethod('stop'); } catch (_) {}
    _recog = null;
  }

  void dispose() => stop();
}
