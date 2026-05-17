// OAuth token store.
//
// Primary storage is `flutter_secure_storage` (Android Keystore, iOS
// Keychain, WebCrypto-backed secure storage on HTTPS). The old preview
// shared_preferences keys remain as a migration/fallback path so users
// who connected Gmail before the secure store landed do not lose access.

import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:shared_preferences/shared_preferences.dart';

class TokenStore {
  TokenStore._(this._prefs, this._secure);

  final SharedPreferences _prefs;
  final FlutterSecureStorage _secure;
  final Map<String, String?> _cache = <String, String?>{};

  static const _secureOptions = FlutterSecureStorage(
    aOptions: AndroidOptions(
      encryptedSharedPreferences: true,
      resetOnError: true,
    ),
    webOptions: WebOptions(
      dbName: 'mezaam_secure',
      publicKey: 'mezaam_secure_tokens',
    ),
  );

  static Future<TokenStore> open() async {
    final prefs = await SharedPreferences.getInstance();
    final store = TokenStore._(prefs, _secureOptions);
    await store._load();
    return store;
  }

  static const _kAccess = 'meza.google.access';
  static const _kRefresh = 'meza.google.refresh';
  static const _kEmail = 'meza.google.email';
  static const _kProvider = 'meza.mail.provider';
  static const _kVenmailToken = 'meza.venmail.token';
  static const _kVenmailEmail = 'meza.venmail.email';
  static const _kVenmailName = 'meza.venmail.name';

  Future<void> write({
    required String accessToken,
    required String refreshToken,
    String? email,
  }) async {
    await _write(_kAccess, accessToken);
    await _write(_kRefresh, refreshToken);
    if (email != null) await _write(_kEmail, email);
    await _write(_kProvider, 'gmail');
  }

  Future<void> writeVenmail({
    required String token,
    required String email,
    String name = '',
  }) async {
    await _write(_kVenmailToken, token);
    await _write(_kVenmailEmail, email);
    await _write(_kVenmailName, name);
    await _write(_kProvider, 'venmail');
  }

  String? readAccessToken() => _cache[_kAccess];
  String? readRefreshToken() => _cache[_kRefresh];
  String? readEmail() => _cache[_kEmail];
  String? readProvider() => _cache[_kProvider];
  String? readVenmailToken() => _cache[_kVenmailToken];
  String? readVenmailEmail() => _cache[_kVenmailEmail];
  String? readVenmailName() => _cache[_kVenmailName];

  Future<void> clear() async {
    for (final key in [
      _kAccess,
      _kRefresh,
      _kEmail,
      _kProvider,
      _kVenmailToken,
      _kVenmailEmail,
      _kVenmailName,
    ]) {
      _cache.remove(key);
      try {
        await _secure.delete(key: key);
      } catch (_) {
        // Fall back cleanup below still removes old preview values.
      }
      await _prefs.remove(key);
    }
  }

  Future<void> _load() async {
    for (final key in [
      _kAccess,
      _kRefresh,
      _kEmail,
      _kProvider,
      _kVenmailToken,
      _kVenmailEmail,
      _kVenmailName,
    ]) {
      final secureValue = await _readSecure(key);
      final legacyValue = _prefs.getString(key);
      final value = secureValue ?? legacyValue;
      _cache[key] = value;
      if (secureValue == null && legacyValue != null) {
        try {
          await _secure.write(key: key, value: legacyValue);
          await _prefs.remove(key);
        } catch (_) {
          // Keep legacy value as a fallback when secure storage is not
          // available on this preview platform.
        }
      }
    }
  }

  Future<void> _write(String key, String value) async {
    _cache[key] = value;
    try {
      await _secure.write(key: key, value: value);
      await _prefs.remove(key);
    } catch (_) {
      await _prefs.setString(key, value);
    }
  }

  Future<String?> _readSecure(String key) async {
    try {
      return await _secure.read(key: key);
    } catch (_) {
      return null;
    }
  }
}
