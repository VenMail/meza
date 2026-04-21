import 'dart:async';
import 'dart:html' as html;

/// Opens [authorizationUrl] in a popup (600×700) and awaits a
/// `postMessage` from the Mezaam OAuth callback page.
/// Returns the `code` string on success, or null on cancel/error.
Future<String?> signInWithGooglePopup(String authorizationUrl) async {
  final popup = html.window.open(
    authorizationUrl,
    'meza-oauth',
    'width=600,height=700,scrollbars=yes,resizable=yes',
  );

  // ignore: unnecessary_null_comparison
  if (popup == null) {
    // Popup was blocked by browser (browser-dependent; check at runtime).
    return null;
  }

  final completer = Completer<String?>();
  late html.EventListener listener;

  // Timeout in case user closes the popup without completing.
  final timer = Timer(const Duration(minutes: 5), () {
    if (!completer.isCompleted) completer.complete(null);
  });

  listener = (html.Event event) {
    final msg = event as html.MessageEvent;
    final data = msg.data;
    if (data is! Map) return;
    if (data['type'] != 'meza-oauth') return;
    timer.cancel();
    if (data['error'] != null) {
      completer.complete(null);
    } else {
      completer.complete(data['code'] as String?);
    }
    html.window.removeEventListener('message', listener);
    try { popup.close(); } catch (_) {}
  };

  html.window.addEventListener('message', listener);
  final code = await completer.future;
  html.window.removeEventListener('message', listener);
  return code;
}
