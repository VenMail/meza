// Stub for non-web platforms — web_oauth_web.dart is used on web.
Future<String?> signInWithGooglePopup(String authorizationUrl) async {
  // Mobile uses flutter_web_auth_2, not this.
  return null;
}
