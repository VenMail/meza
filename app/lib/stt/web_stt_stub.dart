// Stub for non-web platforms. Selected when dart.library.html is absent.
// The real implementation lives in web_stt.dart.

bool get isSpeechRecognitionSupported => false;

Future<String?> transcribeOnce({
  Duration timeout = const Duration(seconds: 30),
  String language = 'en-US',
}) async => null;

class WebSttSession {
  WebSttSession({
    String language = 'en-US',
    void Function(String)? onInterimResult,
    void Function(String)? onFinalResult,
  });

  bool get isSupported => false;
  void start() {}
  void stop() {}
  void dispose() {}
}
