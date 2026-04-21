// Minimal token store for the preview build.
//
// Backed by `shared_preferences`. Not encrypted at rest on Windows —
// tokens live in the user-profile AppData directory. On Android the
// underlying SharedPreferences file is `/data/data/<app>/shared_prefs/`,
// which is private to the app's UID. For the preview release this is
// an acceptable tradeoff; the full `flutter_secure_storage` story is
// re-enabled when we have an ATL-capable Windows toolchain (see
// pubspec.yaml comment for context).

import 'package:shared_preferences/shared_preferences.dart';

class TokenStore {
  TokenStore._(this._prefs);
  final SharedPreferences _prefs;

  static Future<TokenStore> open() async {
    final prefs = await SharedPreferences.getInstance();
    return TokenStore._(prefs);
  }

  static const _kAccess = 'meza.google.access';
  static const _kRefresh = 'meza.google.refresh';
  static const _kEmail = 'meza.google.email';

  Future<void> write({
    required String accessToken,
    required String refreshToken,
    String? email,
  }) async {
    await _prefs.setString(_kAccess, accessToken);
    await _prefs.setString(_kRefresh, refreshToken);
    if (email != null) await _prefs.setString(_kEmail, email);
  }

  String? readAccessToken() => _prefs.getString(_kAccess);
  String? readRefreshToken() => _prefs.getString(_kRefresh);
  String? readEmail() => _prefs.getString(_kEmail);

  Future<void> clear() async {
    await _prefs.remove(_kAccess);
    await _prefs.remove(_kRefresh);
    await _prefs.remove(_kEmail);
  }
}
