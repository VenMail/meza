// Stub for non-web platforms — web_oauth_web.dart is used on web.
class WebOauthCallback {
  const WebOauthCallback({this.code, this.error, this.state});

  final String? code;
  final String? error;
  final String? state;
}

Future<WebOauthCallback?> signInWithGooglePopup(String authorizationUrl) async {
  // Mobile uses flutter_web_auth_2, not this.
  return null;
}
