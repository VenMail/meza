// ignore_for_file: avoid_web_libraries_in_flutter, deprecated_member_use

import 'dart:async';
import 'dart:html' as html;

class WebOauthCallback {
  const WebOauthCallback({this.code, this.error, this.state});

  final String? code;
  final String? error;
  final String? state;
}

/// Opens [authorizationUrl] in a popup (600×700) and awaits a
/// `postMessage` from the Mezaam OAuth callback page.
/// Returns the OAuth callback values, or null on cancel/timeout.
Future<WebOauthCallback?> signInWithGooglePopup(
  String authorizationUrl,
) async {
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

  final completer = Completer<WebOauthCallback?>();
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
      completer.complete(WebOauthCallback(
        error: data['error'] as String?,
        state: data['state'] as String?,
      ));
    } else {
      completer.complete(WebOauthCallback(
        code: data['code'] as String?,
        state: data['state'] as String?,
      ));
    }
    html.window.removeEventListener('message', listener);
    try {
      popup.close();
    } catch (_) {}
  };

  html.window.addEventListener('message', listener);
  final code = await completer.future;
  html.window.removeEventListener('message', listener);
  return code;
}
